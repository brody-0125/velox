#![recursion_limit = "512"]
use std::{env,fs,path::PathBuf,sync::{Arc,atomic::{AtomicBool,Ordering}},time::{Instant,Duration}};
use sha2::{Sha256,Digest};
use velox_metrics_exporter::{*,http_sink::{experiment::{stores,Store,Sample},SinkReceipt}};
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
    ->(Vec<Store>,Vec<(u64,Sample)>) {
    let lanes=stores.len();
    let mut handles=Vec::new();
    for (i,mut spool) in stores.into_iter().enumerate() {
        let sink=sink.clone();
        handles.push(tokio::task::spawn_local(async move {
            let mut samples=Vec::with_capacity(n/lanes+1);
            for k in (i..n).step_by(lanes) {
                let start=Instant::now();
                spool.sample=Sample::default();
                let receipt=sink.measure(outcome(base+k,size),&mut spool,None,false).await.unwrap();
                assert_eq!(receipt,SinkReceipt::AcceptedByHttpEndpoint);
                samples.push((start.elapsed().as_micros() as u64,spool.sample));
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
    let [lanes,cap,n,warm,size,delay]:[usize;6]=a[3..].iter().map(|s|s.parse().unwrap()).collect::<Vec<_>>().try_into().unwrap();
    let make=||PersistentTelemetryQueue::new(root.join("p"),root.join("f"));
    let sink=Arc::new(ResilientOtlpHttpSink::new(&a[2],10000,WireFormat::OtlpJson).unwrap());
    let (workers,writer)=stores(lanes,cap,delay as u64,make);
    let (workers,_)=phase(sink.clone(),workers,0,warm,size).await;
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
    let start=Instant::now();
    let (workers,items)=phase(sink,workers,warm,n,size).await;
    let seconds=start.elapsed().as_secs_f64();
    stop.store(true,Ordering::Relaxed);
    // Drain outstanding wakeups before joining. No extra sleeps on the executor.
    let mut lag=meter.await.unwrap();
    let (peak,mean)=pulse.join().unwrap();
    let peak=peak.max(rss());
    drop(workers);
    if let Some(w)=writer{w.join().unwrap();}
    let class=if size==1 {SpoolClass::SecurityAudit}else{SpoolClass::MediumWindow};
    let ledger=make().delivery_ledger(class).unwrap();
    assert_eq!(n+warm,ledger.len());
    assert!(ledger.iter().all(|r|r.state==DeliveryState::Accepted && r.count==size));
    let mut keys:Vec<_>=ledger.iter().map(|r|r.id.as_str()).collect();
    keys.sort();
    let ids=format!("{:x}",Sha256::digest(keys.join("\n").as_bytes()));
    let mut latency:Vec<_>=items.iter().map(|s|s.0).collect();
    let mut queue:Vec<_>=items.iter().map(|s|s.1.queue_us).collect();
    let avg=|f:fn(&Sample)->u64|items.iter().map(|x|f(&x.1)).sum::<u64>() as f64/n as f64;
    let mut out=json!({
        "n":n,"warm":warm,"lanes":lanes,"capacity":cap,"batch":size,"delay":delay,
        "time":seconds,"rps":n as f64/seconds,
        "p50":pct(&mut latency,50),"p95":pct(&mut latency,95),"p99":pct(&mut latency,99),
        "lag_p99":pct(&mut lag,99),"lag_max":lag.last().unwrap(),"pulses":lag.len(),
        "late5":lag.iter().filter(|x|**x>5000).count(),
        "peak_kib":peak,"avg_kib":mean,"queue_p99":pct(&mut queue,99),
        "stage":avg(|s|s.stage_us),"ack":avg(|s|s.ack_us),"http":avg(|s|s.http_us),
        "queue":avg(|s|s.queue_us),"admit":avg(|s|s.admission_us),"full":avg(|s|s.full)/2.0,
        "ids":ids,"verified":ledger.len()
    });
    out["io_fraction"]=json!((avg(|s|s.stage_us)+avg(|s|s.ack_us))*n as f64/(seconds*1e6));
    println!("{out}");
}
