use std::process::Command;

use anyhow::Result;
use crossbeam::channel::{unbounded, Receiver, Sender};

#[derive(Debug, Clone)]
pub struct TestRunner {
    _send_request: Sender<TestRequest>,
    _recv_response: Receiver<TestResponse>,
}

impl TestRunner {
    pub fn new() -> Result<Self> {
        let (tx_request, rx_request) = unbounded();
        let (tx_response, rx_response) = unbounded();

        listen_and_run(rx_request, tx_response);

        Ok(TestRunner {
            _send_request: tx_request,
            _recv_response: rx_response,
        })
    }
}

fn listen_and_run(rx_request: Receiver<TestRequest>, tx_response: Sender<TestResponse>) {}

pub struct TestRequest(String);

#[derive(Debug, Clone)]
pub enum TestResponse {
    Success(String),
    Failed(String),
}
