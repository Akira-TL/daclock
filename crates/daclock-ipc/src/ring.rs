use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::mem::{align_of, size_of};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};

use thiserror::Error;

use crate::protocol::{BitDepth, StreamFormat};

pub const RING_MAGIC: u32 = 0x4441_434C;
pub const RING_VERSION: u32 = 1;
pub const RING_HEADER_BYTES: usize = 192;
const CACHE_LINE_ALIGN: usize = 64;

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
pub enum ReadOutcome {
    Samples {
        read: usize,
        generation: u64,
        format: StreamFormat,
    },
    GenerationChanged {
        generation: u64,
        format: StreamFormat,
        read: usize,
    },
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
    generation: AtomicU64,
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

fn header_ref<'a>(base: *mut u8) -> &'a RingHeader {
    unsafe { &*(base as *const RingHeader) }
}

fn data_slots<'a>(base: *mut u8, capacity: usize) -> &'a [AtomicI32] {
    unsafe {
        let data_ptr = base.add(RING_HEADER_BYTES) as *const AtomicI32;
        std::slice::from_raw_parts(data_ptr, capacity)
    }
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
    let header = header_ref(ptr);
    header.meta.version.store(RING_VERSION, Ordering::Relaxed);
    header
        .meta
        .capacity_samples
        .store(capacity_u32, Ordering::Relaxed);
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
    header.meta.reset_index.store(0, Ordering::Relaxed);
    header.producer.write_index.store(0, Ordering::Relaxed);
    header.consumer.read_index.store(0, Ordering::Relaxed);
    header.meta.generation.store(1, Ordering::Relaxed);
    header.meta.magic.store(RING_MAGIC, Ordering::Release);
    Ok(layout)
}

pub unsafe fn validate_existing_raw_region(
    ptr: *mut u8,
    len: usize,
) -> Result<RingLayout, RingError> {
    validate_raw_region(ptr, len)?;
    let header = header_ref(ptr);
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
    let _ = read_header_format(header)?;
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
        let header = header_ref(self.backing.ptr.as_ptr());
        let initial_format =
            read_header_format(header).expect("initialized ring header must hold valid format");
        let initial_generation = header.meta.generation.load(Ordering::Acquire);
        let producer = RingProducer {
            _backing: Some(Arc::clone(&self.backing)),
            base_ptr: self.backing.ptr.as_ptr(),
            capacity_samples: self.capacity_samples,
            mask: self.capacity_samples - 1,
        };
        let consumer = RingConsumer {
            _backing: Some(self.backing),
            base_ptr: producer.base_ptr,
            capacity_samples: self.capacity_samples,
            mask: self.capacity_samples - 1,
            local_generation: initial_generation,
            local_format: initial_format,
        };
        (producer, consumer)
    }
}

pub struct RingProducer {
    _backing: Option<Arc<OwnedBacking>>,
    base_ptr: *mut u8,
    capacity_samples: usize,
    mask: usize,
}

unsafe impl Send for RingProducer {}

impl RingProducer {
    pub unsafe fn from_raw_parts(ptr: *mut u8, len: usize) -> Result<Self, RingError> {
        let layout = unsafe { validate_existing_raw_region(ptr, len)? };
        Ok(Self {
            _backing: None,
            base_ptr: ptr,
            capacity_samples: layout.capacity_samples,
            mask: layout.capacity_samples - 1,
        })
    }

    pub fn capacity_samples(&self) -> usize {
        self.capacity_samples
    }

    pub fn generation(&self) -> u64 {
        header_ref(self.base_ptr)
            .meta
            .generation
            .load(Ordering::Relaxed)
    }

    pub fn write(&mut self, samples: &[i32]) -> usize {
        if samples.is_empty() {
            return 0;
        }
        let header = header_ref(self.base_ptr);
        let write_idx = header.producer.write_index.load(Ordering::Relaxed);
        let read_idx = header.consumer.read_index.load(Ordering::Acquire);
        let used = write_idx.saturating_sub(read_idx) as usize;
        let free = self.capacity_samples.saturating_sub(used);
        let to_write = free.min(samples.len());
        if to_write == 0 {
            return 0;
        }
        let slots = data_slots(self.base_ptr, self.capacity_samples);
        for (offset, &sample) in samples[..to_write].iter().enumerate() {
            let slot_idx = ((write_idx as usize).wrapping_add(offset)) & self.mask;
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
        let header = header_ref(self.base_ptr);
        let write_idx = header.producer.write_index.load(Ordering::Relaxed);
        header
            .meta
            .channels
            .store(u32::from(next_format.channels), Ordering::Relaxed);
        header
            .meta
            .sample_rate_hz
            .store(next_format.sample_rate_hz, Ordering::Relaxed);
        header
            .meta
            .bit_depth
            .store(encode_bit_depth(next_format.bit_depth), Ordering::Relaxed);
        header.meta.reset_index.store(write_idx, Ordering::Relaxed);
        let prev = header.meta.generation.fetch_add(1, Ordering::Release);
        Ok(prev.wrapping_add(1))
    }
}

pub struct RingConsumer {
    _backing: Option<Arc<OwnedBacking>>,
    base_ptr: *mut u8,
    capacity_samples: usize,
    mask: usize,
    local_generation: u64,
    local_format: StreamFormat,
}

unsafe impl Send for RingConsumer {}

impl RingConsumer {
    pub unsafe fn from_raw_parts(ptr: *mut u8, len: usize) -> Result<Self, RingError> {
        let layout = unsafe { validate_existing_raw_region(ptr, len)? };
        let header = header_ref(ptr);
        let initial_format = read_header_format(header)?;
        let initial_generation = header.meta.generation.load(Ordering::Acquire);
        Ok(Self {
            _backing: None,
            base_ptr: ptr,
            capacity_samples: layout.capacity_samples,
            mask: layout.capacity_samples - 1,
            local_generation: initial_generation,
            local_format: initial_format,
        })
    }

    pub fn generation(&self) -> u64 {
        self.local_generation
    }

    pub fn format(&self) -> StreamFormat {
        self.local_format
    }

    pub fn read(&mut self, output: &mut [i32]) -> ReadOutcome {
        let header = header_ref(self.base_ptr);
        let current_gen = header.meta.generation.load(Ordering::Acquire);
        let mut generation_changed = false;
        let mut read_idx = header.consumer.read_index.load(Ordering::Relaxed);

        if current_gen != self.local_generation {
            let reset_target = header.meta.reset_index.load(Ordering::Relaxed);
            if let Ok(next_format) = read_header_format(header) {
                self.local_format = next_format;
            }
            self.local_generation = current_gen;
            if read_idx < reset_target {
                read_idx = reset_target;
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
            let slots = data_slots(self.base_ptr, self.capacity_samples);
            for (offset, dst) in output[..to_read].iter_mut().enumerate() {
                let slot_idx = ((read_idx as usize).wrapping_add(offset)) & self.mask;
                *dst = slots[slot_idx].load(Ordering::Relaxed);
            }
            header
                .consumer
                .read_index
                .store(read_idx.wrapping_add(to_read as u64), Ordering::Release);
        }

        if generation_changed {
            ReadOutcome::GenerationChanged {
                generation: self.local_generation,
                format: self.local_format,
                read: to_read,
            }
        } else {
            ReadOutcome::Samples {
                read: to_read,
                generation: self.local_generation,
                format: self.local_format,
            }
        }
    }
}
