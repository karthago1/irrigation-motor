#![no_std]

extern crate alloc;

use core::sync::atomic::{AtomicBool, Ordering};

use alloc::string::ToString;
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel};
use server::Response;

use crate::{motor::Motor, server::MotorCmd};

pub mod motor;
pub mod server;

const FIFO_SIZE: usize = 10;
static CHANNEL_CMD_RES: Channel<CriticalSectionRawMutex, Response, FIFO_SIZE> = Channel::new();
static CHANNEL_CMD: Channel<CriticalSectionRawMutex, MotorCmd, FIFO_SIZE> = Channel::new();
static STATE: AtomicBool = AtomicBool::new(false);

pub async fn communication_task(req: &[u8]) -> anyhow::Result<Response> {
    let req: server::Request = match serde_json::from_slice(req) {
        Ok(req) => req,
        Err(err) => {
            return Ok(server::Response::Error {
                error: err.to_string(),
            })
        }
    };
    log::info!("request {req:?}");
    let res = match req {
        server::Request::Info => Response::Info {
            remaining_time: 0,
            active: STATE.load(Ordering::Relaxed),
        },
        server::Request::Motor(m) => {
            CHANNEL_CMD.send(m).await;
            CHANNEL_CMD_RES.receive().await
        }
        server::Request::Stop => {
            STATE.store(false, Ordering::Relaxed);
            server::Response::Ok
        }
    };
    Ok(res)
}

#[embassy_executor::task]
pub async fn rt_task(mut motor: Motor<'static>) {
    loop {
        let req = CHANNEL_CMD.receive().await;
        CHANNEL_CMD_RES.send(server::Response::Ok).await;
        STATE.store(true, core::sync::atomic::Ordering::Relaxed);
        motor
            .run(
                req.steps,
                req.start_sleep,
                req.acc_us,
                req.min_sleep,
                &STATE,
            )
            .await;
        STATE.store(false, core::sync::atomic::Ordering::Relaxed);
    }
}
