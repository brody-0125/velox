/* Opaque, owner-local Zenoh-pico 1.10.2 observation session. */
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <zenoh-pico.h>

#if !defined(Z_FEATURE_UNSTABLE_API) || Z_FEATURE_AUTO_RECONNECT != 0 || Z_FEATURE_MULTI_THREAD != 1
#error "Use the documented Velox native profile for explicit connection failure/reopen"
#endif
#if Z_FRAG_MAX_SIZE < 65536
#error "Native fragmented-message limit must accommodate the bounded batch frame"
#endif

#define V_RX_CAP 32768u
typedef struct {
    z_owned_session_t session;
    z_owned_subscriber_t subscriber;
    bool subscribed;
    pthread_mutex_t mutex;
    size_t length;
    uint64_t drops;
    unsigned char buffer[V_RX_CAP];
} velox_session;

static void on_sample(z_loaned_sample_t *sample, void *arg) {
    velox_session *h = arg;
    const z_loaned_bytes_t *payload = z_sample_payload(sample);
    size_t length = z_bytes_len(payload);
    pthread_mutex_lock(&h->mutex);
    if (length == 0 || length > V_RX_CAP || h->length != 0) {
        if (h->drops != UINT64_MAX) h->drops++;
    } else {
        z_owned_slice_t slice;
        if (z_bytes_to_slice(payload, &slice) == 0) {
            size_t actual = z_slice_len(z_loan(slice));
            if (actual == length) {
                memcpy(h->buffer, z_slice_data(z_loan(slice)), actual);
                h->length = actual;
            } else if (h->drops != UINT64_MAX) h->drops++;
            z_drop(z_move(slice));
        } else if (h->drops != UINT64_MAX) h->drops++;
    }
    pthread_mutex_unlock(&h->mutex);
}

velox_session *velox_open(const char *locator, uint8_t listen) {
    if (!locator) return NULL;
    z_owned_config_t config;
    if (z_config_default(&config) < 0) return NULL;
    if (zp_config_insert(z_loan_mut(config), Z_CONFIG_MODE_KEY, "peer") < 0 ||
        zp_config_insert(z_loan_mut(config), Z_CONFIG_MULTICAST_SCOUTING_KEY, "false") < 0 ||
        zp_config_insert(z_loan_mut(config), listen ? Z_CONFIG_LISTEN_KEY : Z_CONFIG_CONNECT_KEY, locator) < 0 ||
        zp_config_insert(z_loan_mut(config), Z_CONFIG_CONNECT_EXIT_ON_FAILURE_KEY, "true") < 0 ||
        zp_config_insert(z_loan_mut(config), Z_CONFIG_CONNECT_TIMEOUT_KEY, "0") < 0) {
        z_drop(z_move(config));
        return NULL;
    }
    velox_session *h = calloc(1, sizeof(*h));
    if (!h) { z_drop(z_move(config)); return NULL; }
    if (pthread_mutex_init(&h->mutex, NULL) != 0) {
        z_drop(z_move(config)); free(h); return NULL;
    }
    /* 1.10.2 z_open starts transport/runtime tasks itself by default. */
    if (z_open(&h->session, z_move(config), NULL) < 0) {
        pthread_mutex_destroy(&h->mutex); free(h); return NULL;
    }
    return h;
}

int32_t velox_put(velox_session *h, const char *key, const uint8_t *payload, size_t len) {
    if (!h || !key || !payload || len == 0 || len > V_RX_CAP || z_session_is_closed(z_loan(h->session))) return -1;
    z_view_keyexpr_t ke;
    if (z_view_keyexpr_from_str(&ke, key) < 0) return -2;
    z_owned_bytes_t bytes;
    if (z_bytes_copy_from_buf(&bytes, payload, len) < 0) return -3;
    return z_put(z_loan(h->session), z_loan(ke), z_move(bytes), NULL);
}

int32_t velox_subscribe(velox_session *h, const char *key) {
    if (!h || !key || h->subscribed) return -1;
    z_view_keyexpr_t ke;
    if (z_view_keyexpr_from_str(&ke, key) < 0) return -2;
    z_owned_closure_sample_t callback;
    if (z_closure_sample(&callback, on_sample, NULL, h) < 0) return -3;
    if (z_declare_subscriber(z_loan(h->session), &h->subscriber, z_loan(ke), z_move(callback), NULL) < 0) return -4;
    h->subscribed = true;
    return 0;
}

int32_t velox_poll(velox_session *h, uint8_t *buffer, size_t cap, uint64_t *drops) {
    if (!h || !buffer || !drops || !h->subscribed || cap < V_RX_CAP) return -1;
    pthread_mutex_lock(&h->mutex);
    size_t length = h->length;
    if (length != 0) memcpy(buffer, h->buffer, length);
    h->length = 0;
    *drops = h->drops;
    h->drops = 0;
    pthread_mutex_unlock(&h->mutex);
    return (int32_t)length;
}

void velox_close(velox_session *h) {
    if (!h) return;
    if (h->subscribed) z_drop(z_move(h->subscriber));
    /* Session close stops its runtime before callback context is freed. */
    z_drop(z_move(h->session));
    pthread_mutex_destroy(&h->mutex);
    free(h);
}
