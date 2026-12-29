use parking_lot::Mutex;
use std::time::{Duration, Instant};

struct LimiterState {
    rate_bps: f64,
    tokens: f64,
    capacity: f64,
    last: Instant,
}

pub struct TokenBucketLimiter {
    state: Mutex<LimiterState>,
}

impl TokenBucketLimiter {
    pub fn new(rate_kbps: u64) -> Self {
        let rate_bps = if rate_kbps > 0 {
            (rate_kbps as f64) * 1024.0
        } else {
            0.0
        };
        let cap = (rate_bps * 0.35).max(65536.0);
        Self {
            state: Mutex::new(LimiterState {
                rate_bps,
                tokens: cap,
                capacity: cap,
                last: Instant::now(),
            }),
        }
    }

    pub fn set_rate_kbps(&self, rate_kbps: u64) {
        let mut s = self.state.lock();
        s.rate_bps = if rate_kbps > 0 {
            (rate_kbps as f64) * 1024.0
        } else {
            0.0
        };
        s.capacity = (s.rate_bps * 0.35).max(65536.0);
        s.tokens = s.tokens.min(s.capacity);
        s.last = Instant::now();
    }

    pub async fn acquire(&self, num_bytes: usize) {
        if num_bytes == 0 {
            return;
        }
        loop {
            let sleep_dur = {
                let mut s = self.state.lock();
                if s.rate_bps <= 0.0 {
                    return;
                }
                let now = Instant::now();
                let elapsed = now.duration_since(s.last).as_secs_f64();
                s.last = now;
                s.tokens = (s.tokens + elapsed * s.rate_bps).min(s.capacity);
                let needed = num_bytes as f64;
                if s.tokens >= needed {
                    s.tokens -= needed;
                    return;
                }
                let deficit = needed - s.tokens;
                s.tokens = 0.0;
                Duration::from_secs_f64((deficit / s.rate_bps).max(0.005))
            };
            tokio::time::sleep(sleep_dur).await;
        }
    }
}
