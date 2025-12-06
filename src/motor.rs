use core::sync::atomic::AtomicBool;

use embassy_time::{Duration, Timer};
use esp_hal::gpio::Output;

pub struct Motor<'t> {
    step: Output<'t>,
    enable: Output<'t>,
    sleep: Output<'t>,
    reset: Output<'t>,
}

impl<'t> Motor<'t> {
    pub fn new(
        step: Output<'t>,
        enable: Output<'t>,
        sleep: Output<'t>,
        reset: Output<'t>,
    ) -> Motor<'t> {
        Motor {
            step,
            enable,
            sleep,
            reset,
        }
    }

    pub async fn run(
        &mut self,
        nsteps: u32,
        start_sleep: u32,
        acc_us: u32,
        min_sleep: u32,
        state: &'static AtomicBool,
    ) {
        let mut dur = Duration::from_micros(start_sleep as u64);
        let min_sleep = Duration::from_micros(min_sleep as u64);
        let acc_us = Duration::from_micros(acc_us as u64);

        self.enable.set_low();
        self.sleep.set_high();
        self.reset.set_high();

        Timer::after(Duration::from_millis(5)).await;
        for _ in 0..nsteps {
            self.step.set_high();
            Timer::after(dur).await;

            if !state.load(core::sync::atomic::Ordering::Relaxed) {
                return;
            }
            self.step.set_low();
            Timer::after(dur).await;
            if !state.load(core::sync::atomic::Ordering::Relaxed) {
                return;
            }
            if dur > min_sleep {
                if let Some(new) = dur.checked_sub(acc_us) {
                    dur = new;
                }
            }
        }
        self.enable.set_high();
        self.sleep.set_low();
        self.reset.set_low();
    }
}
