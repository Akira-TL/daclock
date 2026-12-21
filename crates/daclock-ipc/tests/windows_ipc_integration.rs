#![cfg(windows)]

use std::thread;
use std::time::Duration;

use daclock_ipc::{
    BitDepth, ControlRequest, ControlResponse, OperatingMode, SignalPathState, StreamFormat,
    TransportError, WindowsControlPipeClient, WindowsControlPipeServer, WindowsSharedRingClient,
    WindowsSharedRingHost,
};

fn unique_suffix() -> u32 {
    std::process::id()
}

#[test]
fn windows_named_shared_memory_transfers_pcm_and_resets_generation() {
    let mapping = format!(r"Local\daclock-test-ring-{}", unique_suffix());
    let initial = StreamFormat {
        sample_rate_hz: 48_000,
        bit_depth: BitDepth::Pcm24,
        channels: 2,
    };
    let host = WindowsSharedRingHost::create(&mapping, 256, initial)
        .expect("host should create named shared memory");
    let client =
        WindowsSharedRingClient::open(&mapping).expect("client should open named shared memory");

    let mut producer = client.producer().expect("producer should attach");
    let mut consumer = host.consumer().expect("consumer should attach");

    let samples = [-8_388_608, -1, 0, 1, 8_388_607, 0x0012_3456];
    assert_eq!(producer.write(&samples), samples.len());
    let mut out = [0i32; 6];
    let first = consumer.read(&mut out);
    assert_eq!(first.read, samples.len());
    assert_eq!(first.generation, 1);
    assert_eq!(out, samples);

    let next_fmt = StreamFormat {
        sample_rate_hz: 192_000,
        bit_depth: BitDepth::Pcm32,
        channels: 2,
    };
    let new_gen = producer
        .reset_generation(next_fmt)
        .expect("generation reset should succeed");
    assert_eq!(new_gen, 2);
    let fresh = [i32::MIN, 0, i32::MAX];
    assert_eq!(producer.write(&fresh), fresh.len());
    let mut out2 = [0i32; 6];
    let second = consumer.read(&mut out2);
    assert!(second.generation_changed);
    assert_eq!(second.generation, 2);
    assert_eq!(second.format, next_fmt);
    assert_eq!(&out2[..second.read], &fresh);
}

#[test]
fn windows_named_pipe_detects_disconnect_and_allows_reconnect() {
    let pipe_name = format!(r"\\.\pipe\daclock-test-pipe-{}", unique_suffix());
    let server_pipe = pipe_name.clone();

    let server_thread = thread::spawn(move || {
        let server = WindowsControlPipeServer::new(server_pipe);

        let mut conn1 = server.accept().expect("first client should connect");
        let req1 = conn1.recv_request().expect("should receive hello");
        assert!(matches!(req1, ControlRequest::Hello { .. }));
        conn1
            .send_response(&ControlResponse::Ack {
                protocol_version: 1,
            })
            .expect("should send ack");
        let disconnect_err = conn1
            .recv_request()
            .expect_err("drop must signal disconnect");
        assert!(matches!(disconnect_err, TransportError::Disconnected));
        drop(conn1);

        let mut conn2 = server.accept().expect("second client should reconnect");
        let req2 = conn2
            .recv_request()
            .expect("should receive signal path query");
        assert_eq!(req2, ControlRequest::GetSignalPath);
        conn2
            .send_response(&ControlResponse::SignalPath {
                state: SignalPathState {
                    source_format: None,
                    hardware_sample_rate_hz: 48_000,
                    integer_downsampled: false,
                    operating_mode: OperatingMode::SilentBypassBitPerfect,
                    client_connected: true,
                    generation: 1,
                },
            })
            .expect("should send signal path");
    });

    thread::sleep(Duration::from_millis(80));
    let mut client1 =
        WindowsControlPipeClient::connect(&pipe_name).expect("first client should connect");
    client1
        .send_request(&ControlRequest::Hello {
            protocol_version: 1,
            client_name: "test-client-1".to_string(),
        })
        .expect("should send hello");
    let ack = client1.recv_response().expect("should receive ack");
    assert_eq!(
        ack,
        ControlResponse::Ack {
            protocol_version: 1
        }
    );
    drop(client1);

    thread::sleep(Duration::from_millis(80));
    let mut client2 =
        WindowsControlPipeClient::connect(&pipe_name).expect("second client should connect");
    client2
        .send_request(&ControlRequest::GetSignalPath)
        .expect("should send get signal path");
    let resp = client2.recv_response().expect("should receive signal path");
    assert!(matches!(resp, ControlResponse::SignalPath { .. }));

    server_thread.join().expect("server thread should finish");
}
