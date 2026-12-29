use super::*;
use std::time::Instant;
use tokio::sync::{mpsc, oneshot};
type Q = PersistentTelemetryQueue;
type Op = Box<dyn FnOnce(&mut Q) + Send>;
#[derive(Default, Clone, Copy)]
pub struct Sample {
    pub stage_us: u64, pub ack_us: u64, pub http_us: u64,
    pub queue_us: u64, pub admission_us: u64, pub full: u64,
}
fn us(t: Instant) -> u64 { t.elapsed().as_micros() as u64 }
enum Target { Inline(Q), Writer(mpsc::Sender<Op>) }
pub struct Store { target: Target, delay_us: u64, pub sample: Sample }

pub fn stores(n:usize, capacity:usize, delay_us:u64, make:impl Fn()->Q)
    -> (Vec<Store>, Option<std::thread::JoinHandle<()>>) {
    let (tx, handle) = if capacity == 0 { (None,None) } else {
        let (tx,mut rx) = mpsc::channel::<Op>(capacity);
        let mut spool = make();
        let handle = std::thread::Builder::new().name("spool-writer".into()).spawn(move|| {
            while let Some(work) = rx.blocking_recv() { work(&mut spool); }
        }).unwrap();
        (Some(tx),Some(handle))
    };
    let stores=(0..n).map(|_|Store {
        target: match &tx {Some(tx)=>Target::Writer(tx.clone()),None=>Target::Inline(make())},
        delay_us,sample: Sample::default()
    }).collect();
    (stores,handle)
}

fn perform<R>(q:&mut Q, delay:u64, work: impl FnOnce(&mut Q)->R)->(R,u64) {
    let start=Instant::now();
    if delay>0 {std::thread::sleep(Duration::from_micros(delay));}
    (work(q),us(start))
}
impl Store {
    fn record(&mut self, stage:bool, cost:u64) {
        if stage {self.sample.stage_us+=cost;} else {self.sample.ack_us+=cost;}
    }
    fn inline<R>(&mut self, stage:bool, work:impl FnOnce(&mut Q)->R)->R {
        let Target::Inline(q)=&mut self.target else {unreachable!()};
        let (value,cost)=perform(q,self.delay_us,work);
        self.record(stage,cost);
        value
    }
    async fn dispatch<R:Send+'static>(&mut self, stage:bool,
        work:impl FnOnce(&mut Q)->io::Result<R> + Send + 'static)->io::Result<R> {
        let Target::Writer(tx)=&self.target else {return self.inline(stage,work)};
        let delay=self.delay_us;
        let enter=Instant::now();
        self.sample.full+=u64::from(tx.capacity()==0);
        let permit=tx.reserve().await.map_err(|_|io::Error::other("writer closed"))?;
        self.sample.admission_us+=us(enter);
        let (reply, result)=oneshot::channel();
        permit.send(Box::new(move|q| {
            let wait=us(enter);
            let (v,cost)=perform(q,delay,work);
            let _=reply.send((v,cost,wait));
        }));
        let (v,cost,wait)=result.await.map_err(|_|io::Error::other("writer stopped"))?;
        self.record(stage,cost);
        self.sample.queue_us+=wait;
        v
    }
}
