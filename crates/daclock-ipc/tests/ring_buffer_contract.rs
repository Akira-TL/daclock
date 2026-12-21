use std::thread;

use daclock_ipc::{
    BitDepth, RING_HEADER_BYTES, ReadOutcome, RingError, RingLayout, SharedRingBuffer, StreamFormat,
};

fn format_pcm(sample_rate_hz: u32, bit_depth: BitDepth) -> StreamFormat {
    StreamFormat {
        sample_rate_hz,
        bit_depth,
        channels: 2,
    }
}

#[test]
fn layout_rejects_non_power_of_two_and_computes_exact_size() {
    assert_eq!(RingLayout::new(0), Err(RingError::InvalidCapacity(0)));
    assert_eq!(RingLayout::new(1), Err(RingError::InvalidCapacity(1)));
    assert_eq!(RingLayout::new(3), Err(RingError::InvalidCapacity(3)));

    let layout = RingLayout::new(1024).expect("power-of-two capacity should succeed");
    assert_eq!(layout.capacity_samples, 1024);
    assert_eq!(layout.total_bytes, RING_HEADER_BYTES + 1024 * 4);
}

#[test]
fn preserves_16_24_and_32_bit_integer_samples_bit_exact() {
    let cases = [
        (
            format_pcm(44_100, BitDepth::Pcm16),
            vec![i16::MIN as i32, -12345, 0, 1, 12345, i16::MAX as i32],
        ),
        (
            format_pcm(96_000, BitDepth::Pcm24),
            vec![-8_388_608, -1, 0, 1, 8_388_607, 0x005A_A55A],
        ),
        (
            format_pcm(192_000, BitDepth::Pcm32),
            vec![i32::MIN, i32::MIN + 1, -1, 0, 1, 0x55AA_55AA, i32::MAX],
        ),
    ];

    for (format, input) in cases {
        let ring = SharedRingBuffer::allocate(64, format).expect("ring should allocate");
        let (mut producer, mut consumer) = ring.split();

        let written = producer.write(&input);
        assert_eq!(written, input.len());

        let mut output = vec![0i32; input.len()];
        let outcome = consumer.read(&mut output);
        assert_eq!(
            outcome,
            ReadOutcome::Samples {
                read: input.len(),
                generation: 1,
                format,
            }
        );
        assert_eq!(output, input);
    }
}

#[test]
fn generation_reset_discards_stale_samples_and_switches_format() {
    let initial = format_pcm(44_100, BitDepth::Pcm16);
    let next = format_pcm(192_000, BitDepth::Pcm24);
    let ring = SharedRingBuffer::allocate(32, initial).expect("ring should allocate");
    let (mut producer, mut consumer) = ring.split();

    assert_eq!(producer.write(&[10, 20, 30, 40]), 4);
    let new_gen = producer
        .reset_generation(next)
        .expect("generation reset should succeed");
    assert_eq!(new_gen, 2);

    let fresh_samples = [1001, 2002, 3003];
    assert_eq!(producer.write(&fresh_samples), fresh_samples.len());

    let mut out = vec![0i32; 8];
    let outcome = consumer.read(&mut out);
    assert_eq!(
        outcome,
        ReadOutcome::GenerationChanged {
            generation: 2,
            format: next,
            read: fresh_samples.len(),
        }
    );
    assert_eq!(&out[..fresh_samples.len()], &fresh_samples);
}

#[test]
fn concurrent_spsc_transfer_preserves_order_across_many_wraparounds() {
    let format = format_pcm(192_000, BitDepth::Pcm32);
    let ring = SharedRingBuffer::allocate(256, format).expect("ring should allocate");
    let (mut producer, mut consumer) = ring.split();

    let total_samples: usize = 200_000;
    let producer_thread = thread::spawn(move || {
        let mut next_val: i32 = 1;
        let mut sent = 0usize;
        let mut batch = [0i32; 37];
        while sent < total_samples {
            let chunk = (total_samples - sent).min(batch.len());
            for slot in &mut batch[..chunk] {
                *slot = next_val;
                next_val = next_val.wrapping_add(1);
            }
            let mut offset = 0;
            while offset < chunk {
                let n = producer.write(&batch[offset..chunk]);
                if n == 0 {
                    thread::yield_now();
                } else {
                    offset += n;
                }
            }
            sent += chunk;
        }
    });

    let mut received = 0usize;
    let mut expected_val: i32 = 1;
    let mut buf = [0i32; 53];
    while received < total_samples {
        match consumer.read(&mut buf) {
            ReadOutcome::Samples { read, .. } | ReadOutcome::GenerationChanged { read, .. } => {
                if read == 0 {
                    thread::yield_now();
                    continue;
                }
                for &sample in &buf[..read] {
                    assert_eq!(sample, expected_val);
                    expected_val = expected_val.wrapping_add(1);
                }
                received += read;
            }
        }
    }

    producer_thread
        .join()
        .expect("producer thread should finish");
    assert_eq!(received, total_samples);
}

#[test]
fn raw_shared_memory_attach_validates_alignment_header_and_transfers() {
    #[repr(C, align(64))]
    struct AlignedPage([u8; 512]);

    let mut page = AlignedPage([0u8; 512]);
    let base = page.0.as_mut_ptr();
    let format = format_pcm(96_000, BitDepth::Pcm24);

    unsafe {
        let unaligned = base.add(4);
        assert_eq!(
            daclock_ipc::init_raw_region(unaligned, 508, 32, format),
            Err(RingError::UnalignedPointer)
        );
        assert_eq!(
            daclock_ipc::validate_existing_raw_region(base, 512),
            Err(RingError::InvalidHeader)
        );
        let layout =
            daclock_ipc::init_raw_region(base, 512, 32, format).expect("raw init should succeed");
        assert_eq!(layout.total_bytes, RING_HEADER_BYTES + 32 * 4);

        let mut producer = daclock_ipc::RingProducer::from_raw_parts(base, 512)
            .expect("producer attach should succeed");
        let mut consumer = daclock_ipc::RingConsumer::from_raw_parts(base, 512)
            .expect("consumer attach should succeed");

        let payload = [-8_388_608, 42, 8_388_607];
        assert_eq!(producer.write(&payload), payload.len());
        let mut out = [0i32; 3];
        assert_eq!(
            consumer.read(&mut out),
            ReadOutcome::Samples {
                read: 3,
                generation: 1,
                format,
            }
        );
        assert_eq!(out, payload);
    }
}
