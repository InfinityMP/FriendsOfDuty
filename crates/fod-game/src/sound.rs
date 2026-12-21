//! Sound: what the console would play goes to this computer's speakers.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use fod_runtime::io::Speaker;
use fod_runtime::report;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};

/// Times the speakers found nothing to play, for developers.
pub static GAPS: AtomicU64 = AtomicU64::new(0);

/// How loud it is, of 100.
pub static VOLUME: AtomicU32 = AtomicU32::new(100);

type Queue = Arc<Mutex<VecDeque<[f32; 2]>>>;

pub struct Speakers {
    queue: Queue,
    /// How much should always be waiting: enough for the speakers' largest bite and a little more.
    enough: usize,
    /// Also goes here, for developers.
    record: Option<BufWriter<File>>,
    _stream: cpal::Stream,
}

impl Speaker for Speakers {
    fn waiting(&self) -> usize {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
    fn enough(&self) -> usize {
        self.enough
    }
    fn play(&mut self, block: &[[f32; 2]]) {
        if let Some(f) = &mut self.record {
            let bytes: Vec<u8> = block.iter().flatten().flat_map(|v| v.to_le_bytes()).collect();
            if f.write_all(&bytes).and_then(|()| f.flush()).is_err() {
                self.record = None;
            }
        }
        self.queue.lock().unwrap_or_else(PoisonError::into_inner).extend(block);
    }
}

/// Opens the speakers. What they play is also written to `record`, as plain numbers: left and right, 48,000 a second.
pub fn open(record: Option<&Path>) -> Result<Speakers, Box<dyn std::error::Error>> {
    let mut speakers = connect()?;
    speakers.record = record.map(File::create).transpose()?.map(BufWriter::new);
    Ok(speakers)
}

fn connect() -> Result<Speakers, Box<dyn std::error::Error>> {
    let device = cpal::default_host().default_output_device().ok_or("no speakers")?;
    let config = device.default_output_config()?;
    match config.sample_format() {
        cpal::SampleFormat::F32 => start::<f32>(&device, config.into()),
        cpal::SampleFormat::I16 => start::<i16>(&device, config.into()),
        cpal::SampleFormat::I32 => start::<i32>(&device, config.into()),
        f => Err(format!("speakers with samples of type {f}").into()),
    }
}

fn start<T: SizedSample + FromSample<f32> + Send + 'static>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
) -> Result<Speakers, Box<dyn std::error::Error>> {
    let queue = Queue::default();
    let (from, channels) = (queue.clone(), usize::from(config.channels));
    // The console plays 48,000 samples a second; speakers with another rate get values in between.
    let rate = f64::from(config.sample_rate);
    let step = 48_000.0 / rate;
    let (mut at, mut now, mut next) = (0.0f64, [0.0f32; 2], [0.0f32; 2]);
    let mut playing = false;
    let mut loud = 1.0f32;
    let stream = device.build_output_stream(
        config,
        move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut queue = from.lock().unwrap_or_else(PoisonError::into_inner);
            // Ears hear half as loud at about a quarter.
            let wanted = (VOLUME.load(Relaxed) as f32 / 100.0).powi(2);
            for frame in out.chunks_exact_mut(channels) {
                at += step;
                while at >= 1.0 {
                    at -= 1.0;
                    now = next;
                    match queue.pop_front() {
                        Some(v) => (next, playing) = (v, true),
                        None => {
                            next = [now[0] * 0.98, now[1] * 0.98];
                            if std::mem::take(&mut playing) {
                                GAPS.fetch_add(1, Relaxed);
                            }
                        }
                    }
                }
                let t = at as f32;
                // Little by little, as a jump would click.
                loud += (wanted - loud).clamp(-0.001, 0.001);
                let v = [0, 1].map(|n| ((now[n] + (next[n] - now[n]) * t) * loud).clamp(-1.0, 1.0));
                match frame {
                    [one] => *one = T::from_sample_((v[0] + v[1]) / 2.0),
                    [left, right, rest @ ..] => {
                        (*left, *right) = (T::from_sample_(v[0]), T::from_sample_(v[1]));
                        rest.iter_mut().for_each(|r| *r = T::from_sample_(0.0));
                    }
                    [] => {}
                }
            }
        },
        |e| report::log(&format!("sound: {e}")),
        None,
    )?;
    stream.play()?;
    let bite = stream.buffer_size().unwrap_or(1024) as usize;
    report::log(&format!("sound: {rate} samples a second, {channels} channels, {bite} at a time"));
    Ok(Speakers { queue, enough: (bite as f64 * step) as usize + 512, record: None, _stream: stream })
}
