use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::hint::spin_loop;
use std::mem::{align_of, size_of};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering, fence};

use thiserror::Error;

use crate::protocol::{BitDepth, StreamFormat};

pub const RING_MAGIC: u32 = 0x4441_434C;
pub const RING_VERSION: u32 = 1;
pub const RING_HEADER_BYTES: usize = 192;
const CACHE_LINE_ALIGN: usize = 64;
const INITIAL_META_SEQ: u64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RingLayout {
    pub capacity_samples: usize,
    pub total_bytes: usize,
}

impl RingLayout {
    pub fn new(capacity_samples: usize) -> Result<Self, RingError> {
        if capacity_samples < 2 || !capacity_samples.is_power_of_two() {
            return Err(RingError::InvalidCapacity(capacity_samples));
        }
        let sample_bytes = capacity_samples
            .checked_mul(size_of::<i32>())
            .ok_or(RingError::InvalidCapacity(capacity_samples))?;
        let total_bytes = RING_HEADER_BYTES
            .checked_add(sample_bytes)
            .ok_or(RingError::InvalidCapacity(capacity_samples))?;
        Ok(Self {
            capacity_samples,
            total_bytes,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadOutcome {
    pub read: usize,
    pub generation: u64,
    pub format: StreamFormat,
    pub generation_changed: bool,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RingError {
    #[error("ring capacity must be a power of two and at least 2, got {0}")]
    InvalidCapacity(usize),
    #[error("invalid stream format")]
    InvalidStreamFormat,
    #[error("shared memory region too small: expected at least {expected}, got {actual}")]
    RegionTooSmall { expected: usize, actual: usize },
    #[error("shared memory pointer is not 64-byte aligned")]
    UnalignedPointer,
    #[error("invalid shared memory header magic or version")]
    InvalidHeader,
}

#[repr(C, align(64))]
struct MetaLine {
    magic: AtomicU32,
    version: AtomicU32,
    capacity_samples: AtomicU32,
    channels: AtomicU32,
    sample_rate_hz: AtomicU32,
    bit_depth: AtomicU32,
    meta_seq: AtomicU64,
    reset_index: AtomicU64,
    _pad: [u8; 24],
}

#[repr(C, align(64))]
struct ProducerLine {
    write_index: AtomicU64,
    _pad: [u8; 56],
}

#[repr(C, align(64))]
struct ConsumerLine {
    read_index: AtomicU64,
    _pad: [u8; 56],
}

#[repr(C, align(64))]
struct RingHeader {
    meta: MetaLine,
    producer: ProducerLine,
    consumer: ConsumerLine,
}

const _: () = assert!(size_of::<MetaLine>() == CACHE_LINE_ALIGN);
const _: () = assert!(size_of::<ProducerLine>() == CACHE_LINE_ALIGN);
const _: () = assert!(size_of::<ConsumerLine>() == CACHE_LINE_ALIGN);
const _: () = assert!(size_of::<RingHeader>() == RING_HEADER_BYTES);
const _: () = assert!(align_of::<RingHeader>() == CACHE_LINE_ALIGN);

#[derive(Clone, Copy)]
struct MetaSnapshot {
    seq: u64,
    generation: u64,
    format: StreamFormat,
    reset_index: u64,
}

fn encode_bit_depth(bit_depth: BitDepth) -> u32 {
    match bit_depth {
        BitDepth::Pcm16 => 16,
        BitDepth::Pcm24 => 24,
        BitDepth::Pcm32 => 32,
    }
}

fn decode_bit_depth(raw: u32) -> Option<BitDepth> {
    match raw {
        16 => Some(BitDepth::Pcm16),
        24 => Some(BitDepth::Pcm24),
        32 => Some(BitDepth::Pcm32),
        _ => None,
    }
}

fn write_header_format(header: &RingHeader, format: StreamFormat) {
    header
        .meta
        .channels
        .store(u32::from(format.channels), Ordering::Relaxed);
    header
        .meta
        .sample_rate_hz
        .store(format.sample_rate_hz, Ordering::Relaxed);
    header
        .meta
        .bit_depth
        .store(encode_bit_depth(format.bit_depth), Ordering::Relaxed);
}

fn read_header_format(header: &RingHeader) -> Result<StreamFormat, RingError> {
    let sample_rate_hz = header.meta.sample_rate_hz.load(Ordering::Relaxed);
    let channels_raw = header.meta.channels.load(Ordering::Relaxed);
    let channels = u16::try_from(channels_raw).map_err(|_| RingError::InvalidHeader)?;
    let bit_depth = decode_bit_depth(header.meta.bit_depth.load(Ordering::Relaxed))
        .ok_or(RingError::InvalidHeader)?;
    let format = StreamFormat {
        sample_rate_hz,
        bit_depth,
        channels,
    };
    format.validate().map_err(|_| RingError::InvalidHeader)
}

fn read_stable_meta(header: &RingHeader) -> Result<MetaSnapshot, RingError> {
    loop {
        let seq1 = header.meta.meta_seq.load(Ordering::Acquire);
        if seq1 < INITIAL_META_SEQ || (seq1 & 1) == 1 {
            if seq1 < INITIAL_META_SEQ {
                return Err(RingError::InvalidHeader);
            }
            spin_loop();
            continue;
        }
        let format_res = read_header_format(header);
        let reset_index = header.meta.reset_index.load(Ordering::Relaxed);
        fence(Ordering::Acquire);
        let seq2 = header.meta.meta_seq.load(Ordering::Relaxed);
        if seq1 == seq2 {
            let format = format_res?;
            return Ok(MetaSnapshot {
                seq: seq1,
                generation: seq1 >> 1,
                format,
                reset_index,
            });
        }
        spin_loop();
    }
}

fn validate_raw_region(ptr: *mut u8, len: usize) -> Result<(), RingError> {
    if ptr.is_null() || !(ptr as usize).is_multiple_of(CACHE_LINE_ALIGN) {
        return Err(RingError::UnalignedPointer);
    }
    if len < RING_HEADER_BYTES {
        return Err(RingError::RegionTooSmall {
            expected: RING_HEADER_BYTES,
            actual: len,
        });
    }
    Ok(())
}

pub unsafe fn init_raw_region(
    ptr: *mut u8,
    len: usize,
    capacity_samples: usize,
    format: StreamFormat,
) -> Result<RingLayout, RingError> {
    format
        .validate()
        .map_err(|_| RingError::InvalidStreamFormat)?;
    let layout = RingLayout::new(capacity_samples)?;
    validate_raw_region(ptr, len)?;
    if len < layout.total_bytes {
        return Err(RingError::RegionTooSmall {
            expected: layout.total_bytes,
            actual: len,
        });
    }
    let capacity_u32 = u32::try_from(capacity_samples)
        .map_err(|_| RingError::InvalidCapacity(capacity_samples))?;
    unsafe {
        std::ptr::write_bytes(ptr, 0, layout.total_bytes);
    }
    let header = unsafe { &*(ptr as *const RingHeader) };
    header.meta.version.store(RING_VERSION, Ordering::Relaxed);
    header
        .meta
        .capacity_samples
        .store(capacity_u32, Ordering::Relaxed);
    write_header_format(header, format);
    header.meta.reset_index.store(0, Ordering::Relaxed);
    header.producer.write_index.store(0, Ordering::Relaxed);
    header.consumer.read_index.store(0, Ordering::Relaxed);
    header
        .meta
        .meta_seq
        .store(INITIAL_META_SEQ, Ordering::Relaxed);
    header.meta.magic.store(RING_MAGIC, Ordering::Release);
    Ok(layout)
}

pub unsafe fn validate_existing_raw_region(
    ptr: *mut u8,
    len: usize,
) -> Result<RingLayout, RingError> {
    validate_raw_region(ptr, len)?;
    let header = unsafe { &*(ptr as *const RingHeader) };
    if header.meta.magic.load(Ordering::Acquire) != RING_MAGIC {
        return Err(RingError::InvalidHeader);
    }
    if header.meta.version.load(Ordering::Relaxed) != RING_VERSION {
        return Err(RingError::InvalidHeader);
    }
    let capacity = header.meta.capacity_samples.load(Ordering::Relaxed) as usize;
    let layout = RingLayout::new(capacity)?;
    if len < layout.total_bytes {
        return Err(RingError::RegionTooSmall {
            expected: layout.total_bytes,
            actual: len,
        });
    }
    let _ = read_stable_meta(header)?;
    Ok(layout)
}

struct OwnedBacking {
    ptr: NonNull<u8>,
    alloc_layout: Layout,
}

unsafe impl Send for OwnedBacking {}
unsafe impl Sync for OwnedBacking {}

impl Drop for OwnedBacking {
    fn drop(&mut self) {
        unsafe {
            dealloc(self.ptr.as_ptr(), self.alloc_layout);
        }
    }
}

struct RingRegion {
    _backing: Option<Arc<OwnedBacking>>,
    base_ptr: *mut u8,
    capacity_samples: usize,
    mask: usize,
}

unsafe impl Send for RingRegion {}

impl RingRegion {
    fn from_owned(backing: Arc<OwnedBacking>, capacity_samples: usize) -> Self {
        let base_ptr = backing.ptr.as_ptr();
        Self {
            _backing: Some(backing),
            base_ptr,
            capacity_samples,
            mask: capacity_samples - 1,
        }
    }

    unsafe fn from_raw(ptr: *mut u8, len: usize) -> Result<Self, RingError> {
        let layout = unsafe { validate_existing_raw_region(ptr, len)? };
        Ok(Self {
            _backing: None,
            base_ptr: ptr,
            capacity_samples: layout.capacity_samples,
            mask: layout.capacity_samples - 1,
        })
    }

    fn header(&self) -> &RingHeader {
        unsafe { &*(self.base_ptr as *const RingHeader) }
    }

    fn data_slots(&self) -> &[AtomicI32] {
        unsafe {
            let data_ptr = self.base_ptr.add(RING_HEADER_BYTES) as *const AtomicI32;
            std::slice::from_raw_parts(data_ptr, self.capacity_samples)
        }
    }
}

pub struct SharedRingBuffer {
    backing: Arc<OwnedBacking>,
    capacity_samples: usize,
}

impl SharedRingBuffer {
    pub fn allocate(capacity_samples: usize, format: StreamFormat) -> Result<Self, RingError> {
        let layout = RingLayout::new(capacity_samples)?;
        let alloc_layout = Layout::from_size_align(layout.total_bytes, CACHE_LINE_ALIGN)
            .map_err(|_| RingError::InvalidCapacity(capacity_samples))?;
        let raw_ptr = unsafe { alloc_zeroed(alloc_layout) };
        let ptr = NonNull::new(raw_ptr).expect("aligned allocation should succeed");
        let backing = Arc::new(OwnedBacking { ptr, alloc_layout });
        unsafe {
            init_raw_region(ptr.as_ptr(), layout.total_bytes, capacity_samples, format)?;
        }
        Ok(Self {
            backing,
            capacity_samples,
        })
    }

    pub fn split(self) -> (RingProducer, RingConsumer) {
        let producer_region =
            RingRegion::from_owned(Arc::clone(&self.backing), self.capacity_samples);
        let consumer_region = RingRegion::from_owned(self.backing, self.capacity_samples);
        let initial = read_stable_meta(consumer_region.header())
            .expect("initialized ring header must hold valid metadata");
        let producer = RingProducer {
            region: producer_region,
        };
        let consumer = RingConsumer {
            region: consumer_region,
            local_generation: initial.generation,
            local_format: initial.format,
        };
        (producer, consumer)
    }
}

pub struct RingProducer {
    region: RingRegion,
}

impl RingProducer {
    pub unsafe fn from_raw_parts(ptr: *mut u8, len: usize) -> Result<Self, RingError> {
        let region = unsafe { RingRegion::from_raw(ptr, len)? };
        Ok(Self { region })
    }

    pub fn capacity_samples(&self) -> usize {
        self.region.capacity_samples
    }

    pub fn generation(&self) -> u64 {
        self.region.header().meta.meta_seq.load(Ordering::Relaxed) >> 1
    }

    pub fn write(&mut self, samples: &[i32]) -> usize {
        if samples.is_empty() {
            return 0;
        }
        let header = self.region.header();
        let write_idx = header.producer.write_index.load(Ordering::Relaxed);
        let read_idx = header.consumer.read_index.load(Ordering::Acquire);
        let used = write_idx.saturating_sub(read_idx) as usize;
        let free = self.region.capacity_samples.saturating_sub(used);
        let to_write = free.min(samples.len());
        if to_write == 0 {
            return 0;
        }
        let slots = self.region.data_slots();
        for (offset, &sample) in samples[..to_write].iter().enumerate() {
            let slot_idx = ((write_idx as usize).wrapping_add(offset)) & self.region.mask;
            slots[slot_idx].store(sample, Ordering::Relaxed);
        }
        header
            .producer
            .write_index
            .store(write_idx.wrapping_add(to_write as u64), Ordering::Release);
        to_write
    }

    pub fn reset_generation(&mut self, next_format: StreamFormat) -> Result<u64, RingError> {
        next_format
            .validate()
            .map_err(|_| RingError::InvalidStreamFormat)?;
        let header = self.region.header();
        let write_idx = header.producer.write_index.load(Ordering::Relaxed);
        let seq = header.meta.meta_seq.load(Ordering::Relaxed);
        header
            .meta
            .meta_seq
            .store(seq.wrapping_add(1), Ordering::Release);
        fence(Ordering::Release);
        write_header_format(header, next_format);
        header.meta.reset_index.store(write_idx, Ordering::Relaxed);
        let next_seq = seq.wrapping_add(2);
        header.meta.meta_seq.store(next_seq, Ordering::Release);
        Ok(next_seq >> 1)
    }
}

pub struct RingConsumer {
    region: RingRegion,
    local_generation: u64,
    local_format: StreamFormat,
}

impl RingConsumer {
    pub unsafe fn from_raw_parts(ptr: *mut u8, len: usize) -> Result<Self, RingError> {
        let region = unsafe { RingRegion::from_raw(ptr, len)? };
        let initial = read_stable_meta(region.header())?;
        Ok(Self {
            region,
            local_generation: initial.generation,
            local_format: initial.format,
        })
    }

    pub fn generation(&self) -> u64 {
        self.local_generation
    }

    pub fn format(&self) -> StreamFormat {
        self.local_format
    }

    pub fn read(&mut self, output: &mut [i32]) -> ReadOutcome {
        let header = self.region.header();
        let mut generation_changed = false;

        loop {
            let meta = read_stable_meta(header).expect("ring metadata must remain valid");
            let mut read_idx = header.consumer.read_index.load(Ordering::Relaxed);

            if meta.generation != self.local_generation {
                self.local_generation = meta.generation;
                self.local_format = meta.format;
                if read_idx < meta.reset_index {
                    read_idx = meta.reset_index;
                    header
                        .consumer
                        .read_index
                        .store(read_idx, Ordering::Release);
                }
                generation_changed = true;
            }

            let write_idx = header.producer.write_index.load(Ordering::Acquire);
            let available = write_idx.saturating_sub(read_idx) as usize;
            let to_read = available.min(output.len());
            if to_read > 0 {
                let slots = self.region.data_slots();
                for (offset, dst) in output[..to_read].iter_mut().enumerate() {
                    let slot_idx = ((read_idx as usize).wrapping_add(offset)) & self.region.mask;
                    *dst = slots[slot_idx].load(Ordering::Relaxed);
                }
            }

            fence(Ordering::Acquire);
            if header.meta.meta_seq.load(Ordering::Relaxed) != meta.seq {
                continue;
            }

            if to_read > 0 {
                header
                    .consumer
                    .read_index
                    .store(read_idx.wrapping_add(to_read as u64), Ordering::Release);
            }

            return ReadOutcome {
                read: to_read,
                generation: self.local_generation,
                format: self.local_format,
                generation_changed,
            };
        }
    }
}
