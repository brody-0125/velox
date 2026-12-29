#![recursion_limit = "512"]
use std::{env,fs,path::PathBuf,sync::{Arc,atomic::{AtomicBool,Ordering}},time::{Instant,Duration}};
use sha2::{Sha256,Digest};
use velox_metrics_exporter::*;
#[cfg(writer)]
use velox_metrics_exporter::http_sink::SpoolWriter;
#[cfg(writer)]
type Store=Arc<SpoolWriter>;
#[cfg(not(writer))]
type Store=PersistentTelemetryQueue;
use velox_metrics_ns::OtelTraceContext;
use velox_spool::{PersistentTelemetryQueue,DeliveryState,SpoolClass};
use serde_json::json;
fn outcome(seq:usize,size:usize)->ExportOutcome {
    let dict=b"traceId resourceSpans telemetry";
    let hash=format!("{:x}",Sha256::digest(dict));
    let mut p=OtlpExportPipeline::new(10000,16384,500,dict,7,&hash,1).unwrap();
    for j in 0..size {
        let i=SpanSampleInput {
            ctx:OtelTraceContext::root(1,(seq*size+j+1) as u64,1).unwrap(),
            is_error:size==1,is_quarantined:false,is_anti_rollback_err:false,
            shm_drop_delta:0,spool_tmpfs_fallback_delta:0,time_trusted:true,
        };
        let event=p.process_span(&i,SpanObservation {
            span_name:"collect",start_utc_ns:1767225600000000000,end_utc_ns:1767225600000001000,
            canon_signal:"speed",ingest_boot_ns:5,
        },1).unwrap();
        if size==1 {return event;}
        assert!(matches!(event, ExportOutcome::Buffered));
    }
    p.flush().unwrap().unwrap()
}
fn rss()->u64 {
    fs::read_to_string("/proc/self/smaps_rollup").unwrap().lines().find(|l|l.starts_with("Rss:")).unwrap()
        .split_whitespace().nth(1).unwrap().parse().unwrap()
}
async fn phase(sink:Arc<ResilientOtlpHttpSink>,stores:Vec<Store>,base:usize,n:usize,size:usize)
    ->(Vec<Store>,Vec<u64>) {
    let lanes=stores.len();
    let mut handles=Vec::new();
    for (i,mut spool) in stores.into_iter().enumerate() {
        let sink=sink.clone();
        handles.push(tokio::task::spawn_local(async move {
            let mut samples=Vec::with_capacity(n/lanes+1);
            for k in (i..n).step_by(lanes) {
                let start=Instant::now();

                #[cfg(writer)]
                let receipt=spool.send(&sink,outcome(base+k,size)).await.unwrap();
                #[cfg(not(writer))]
                let receipt=sink.send(outcome(base+k,size),&mut spool).await.unwrap();
                assert_eq!(receipt,SinkReceipt::AcceptedByHttpEndpoint);
                samples.push(start.elapsed().as_micros() as u64);
            }
            (spool,samples)
        }));
    }
    let mut stores=vec![];let mut samples=Vec::with_capacity(n);
    for h in handles {
        let (q,s)=h.await.unwrap();stores.push(q);samples.extend(s);
    }
    (stores,samples)
}
fn pct(v:&mut [u64],p:usize)->u64 {
    v.sort_unstable();
    v[(v.len()*p).div_ceil(100)-1]
}
#[tokio::main(flavor="current_thread")]
async fn main() {
    tokio::task::LocalSet::new().run_until(run()).await
}
async fn run(){
    let a:Vec<_>=env::args().collect();
    let root=PathBuf::from(&a[1]);
    let [lanes,cap,n,warm,size,budget,delay]:[usize;7]=a[3..].iter().map(|s|s.parse().unwrap()).collect::<Vec<_>>().try_into().unwrap();
    let make=||{
        let q=PersistentTelemetryQueue::new(root.join("p"),root.join("f"));
        if budget>0 { q.with_write_limits(velox_spool::SpoolWriteLimits {
            class_bytes:[128*1024*1024;6],max_attempt_bytes:1<<30, window:Duration::from_secs(600)
        }).unwrap() }else{q}
    };
    let sink=Arc::new(ResilientOtlpHttpSink::new(&a[2],10000,WireFormat::OtlpJson).unwrap());
    #[cfg(writer)]
    let writer=Arc::new(SpoolWriter::start(make(),cap).unwrap());
    #[cfg(writer)]
    let workers=vec![writer.clone();lanes];
    #[cfg(not(writer))]
    let workers=(0..lanes).map(|_|make()).collect();
    velox_spool::timing::reset(delay as u64);
    let (workers,_)=phase(sink.clone(),workers,0,warm,size).await;
    #[cfg(writer)]
    let before=writer.metrics();
    let (tx,mut rx)=tokio::sync::mpsc::unbounded_channel::<Instant>();
    let stop=Arc::new(AtomicBool::new(false));
    let end=stop.clone();
    let meter=tokio::task::spawn_local(async move {
        let mut v=Vec::with_capacity(8192);
        while let Some(t)=rx.recv().await {
            v.push(t.elapsed().as_micros() as u64);
        }
        v
    });
    let pulse=std::thread::spawn(move||{
        let mut next=Instant::now();
        let mut peak=rss();let mut sum=0;let mut count=0;
        while !end.load(Ordering::Relaxed) {
            tx.send(Instant::now()).unwrap();
            if count%10==0 {let x=rss();sum+=x;peak=peak.max(x);}
            count+=1u64;
            next+=Duration::from_millis(1);
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        (peak,sum/count.div_ceil(10).max(1))
    });
    velox_spool::timing::reset(delay as u64);
    let start=Instant::now();
    let (workers,items)=phase(sink,workers,warm,n,size).await;
    let seconds=start.elapsed().as_secs_f64();
    stop.store(true,Ordering::Relaxed);
    // Drain outstanding wakeups before joining. No extra sleeps on the executor.
    let mut lag=meter.await.unwrap();
    let (peak,mean)=pulse.join().unwrap();
    let peak=peak.max(rss());
    drop(workers);
    #[cfg(writer)]
    let after=writer.metrics();
    #[cfg(writer)]
    {
        assert_eq!(after.depth,0);
        assert_eq!(after.io_errors+after.closed_errors+after.abandoned_replies,0);
        assert_eq!(after.submitted,after.completed);
        assert_eq!(after.completed-before.completed,2*n as u64);
        Arc::into_inner(writer).unwrap().shutdown().await.unwrap();
    }
    let class=if size==1 {SpoolClass::SecurityAudit}else{SpoolClass::MediumWindow};
    let ledger=make().delivery_ledger(class).unwrap();
    assert_eq!(n+warm,ledger.len());
    assert!(ledger.iter().all(|r|r.state==DeliveryState::Accepted && r.count==size));
    let mut keys:Vec<_>=ledger.iter().map(|r|r.id.as_str()).collect();
    keys.sort();
    let ids=format!("{:x}",Sha256::digest(keys.join("\n").as_bytes()));
    let [stage,ack,http,mut queue]=velox_spool::timing::samples();
    assert_eq!([stage.len(),ack.len(),http.len()],[n,n,n]);
    assert_eq!(queue.len(),if cap==0 {0} else {2*n});
    let avg=|v:&[u64]| v.iter().sum::<u64>() as f64 / n as f64 / 1000.;
    assert!(avg(&stage)>=delay as f64 && avg(&ack)>=delay as f64);
    let wait_p99=if queue.is_empty(){None}else{Some(pct(&mut queue,99) as f64/1000.)};
    let mut latency=items;
    let mut out=json!({
        "delay_us":delay,"stage_us":avg(&stage),"ack_us":avg(&ack),"http_us":avg(&http),
        "queue_p99_us":wait_p99,"io_fraction":(avg(&stage)+avg(&ack))*n as f64/(seconds*1e6),
        "n":n,"warm":warm,"lanes":lanes,"capacity":cap,"batch":size,"budget":budget,
        "time":seconds,"rps":n as f64/seconds,
        "p50":pct(&mut latency,50),"p95":pct(&mut latency,95),"p99":pct(&mut latency,99),
        "lag_p99":pct(&mut lag,99),"lag_max":lag.last().unwrap(),"pulses":lag.len(),
        "late5":lag.iter().filter(|x|**x>5000).count(),
        "peak_kib":peak,"avg_kib":mean,"ids":ids,"verified":ledger.len()
    });
    #[cfg(writer)]
    {
        let divisor=n as f64 * 1000.0;
        out["queue_us"]=json!((after.queue_ns-before.queue_ns) as f64/divisor);
        out["admission_us"]=json!((after.admission_ns-before.admission_ns) as f64/divisor);
        out["service_us"]=json!((after.service_ns-before.service_ns) as f64/divisor);
        out["full"]=json!((after.full_total-before.full_total) as f64/n as f64/2.);
        out["high_water"]=json!(after.high_water);
    }
    println!("{out}");
}
