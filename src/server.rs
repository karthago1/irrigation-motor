use alloc::string::String;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, Debug)]
pub struct MotorCmd {
    pub steps: u32,
    pub start_sleep: u32,
    pub acc_us: u32,
    pub min_sleep: u32,
}

#[derive(Deserialize, Debug)]
pub enum Request {
    Info,
    Stop,
    Motor(MotorCmd),
}

#[derive(Serialize, Debug)]
#[serde(tag = "type")]
pub enum Response {
    Error { error: String },
    Ok,

    Info { remaining_time: u32, active: bool },
}
