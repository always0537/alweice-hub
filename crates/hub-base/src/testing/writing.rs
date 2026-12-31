use std::path::Path;
use std::time::{Duration, Instant};

use crate::store::write_elsewhere_for;

const HELD: Duration = Duration::from_millis(100);

pub async fn while_writing<T>(data_dir: &Path, work: impl Future<Output = T>) -> T {
    let started = Instant::now();
    let writer = write_elsewhere_for(data_dir, HELD);
    let done = work.await;
    let took = started.elapsed();
    writer.join().unwrap();
    assert!(took >= HELD, "it did not wait: {took:?}");
    done
}
