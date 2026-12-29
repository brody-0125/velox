"""Run once in a disposable checkout of a7e6813. Leave production methods intact."""
from pathlib import Path
lab = Path(__file__).parent
crate = Path('crates/observability/velox-metrics-exporter')
cargo = crate / 'Cargo.toml'
cargo.write_text(cargo.read_text().replace('tokio.workspace = true','tokio = { workspace = true, features = ["sync"] }'))
sink = crate / 'src/http_sink.rs'
original = sink.read_text()
assert 'pub mod experiment;' not in original
# Same checks, serialization, HTTP and receipt logic. Route all disk operations
# through one dispatch point in a separate, benchmark-only copy.
method = original[original.index('    async fn send_checked('):original.index('\n}\nfn class(')]
def sub(old, new, count=1):
    global method
    assert method.count(old)==count, old
    method=method.replace(old,new)
sub('async fn send_checked(', 'pub async fn measure(')
sub('spool: &mut PersistentTelemetryQueue', 'spool: &mut Store')
sub('persist(spool,', 'persist_async(spool,',5)
for reason in ('local-only','not-sent'):
    sub('"'+reason+'")?;', '"'+reason+'").await?;', 2 if reason=='local-only' else 3)
start = method.index('        let pending = spool')
end = method.index('            .map_err(|e|',start)
method=method[:start]+'''        let endpoint = self.endpoint.as_str().as_bytes();
        let pending = match &mut spool.target {
            Target::Inline(_) => spool.inline(true, |q| q.stage_http(class(urgent), &records, endpoint, wire)),
            Target::Writer(_) => {
                let endpoint = endpoint.to_vec();
                let wire = wire.to_vec();
                spool.dispatch(true, move |q| q.stage_http(class(urgent), &records, &endpoint, &wire)).await
            }
        }
'''+method[end:]
sub('.expire_http_before_send(pending)', '.dispatch(false, move |q| q.expire_http_before_send(pending)).await')
sub('.acknowledge_http(pending, response_sha256)', '.dispatch(false, move |q| q.acknowledge_http(pending, response_sha256)).await')
sub('let response = self', 'let http_start = Instant::now();\n        let response = self')
sub('        spool\n            .dispatch(false, move |q| q.acknowledge_http','        spool.sample.http_us = us(http_start);\n        spool\n            .dispatch(false, move |q| q.acknowledge_http')
persist = original[original.index('fn persist('):original.index('#[cfg(test)]')]
persist = persist.replace('fn persist(', 'async fn persist_async(').replace('&mut PersistentTelemetryQueue','&mut Store').replace('.append_records(class(urgent), &items, Some(true))','.dispatch(true, move |q| q.append_records(class(urgent), &items, Some(true))).await')
sink.write_text(original+'\npub mod experiment;\n')
(sink.parent/'http_sink/experiment.rs').write_text((lab/'writer.rs').read_text()+'\nimpl ResilientOtlpHttpSink {\n'+method+'\n}\n'+persist)
(crate/'examples/spool_load.rs').write_text((lab/'load.rs').read_text())
