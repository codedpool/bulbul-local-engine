// SPDX-License-Identifier: GPL-3.0-only
//! Rolling previews for offline decoders. Only the uncommitted window is redecoded.
use bulbul_engine_core::{chunk::split_at_quiet_points, service::Service, Audio, Error};
use bulbul_engine_protocol::{frame, Request, Response};

const RATE: usize = 16_000;

pub struct Live {
    id: u64,
    language: Option<String>,
    hotwords: Vec<String>,
    detected: Option<String>,
    pending: Vec<f32>,
    stable: String,
    decoded: usize,
    interval: usize,
}

// Spend at most about a third of real time on repeat previews. Always
// commit once the window passes eight seconds, and flush on finish.
fn preview_interval(elapsed: std::time::Duration) -> usize {
    ((elapsed.as_secs_f64() * 3.0 * RATE as f64) as usize).clamp(2 * RATE, 5 * RATE)
}

fn append(text: &mut String, part: &str) {
    if !text.is_empty() && !part.trim().is_empty() {
        text.push(' ');
    }
    text.push_str(part.trim());
}

pub async fn handle(
    slot: &mut Option<Live>,
    service: &Service,
    model: &str,
    request: Request,
    bytes: Vec<u8>,
) -> Result<Response, Error> {
    if let Request::StreamStart {
        stream_id,
        hotwords,
        language,
    } = request
    {
        if slot.is_some() {
            return Err(Error::Engine("a live session is already active".into()));
        }
        *slot = Some(Live {
            id: stream_id,
            language,
            hotwords,
            detected: None,
            pending: Vec::new(),
            stable: String::new(),
            decoded: 0,
            interval: 2 * RATE,
        });
        return Ok(Response::Done);
    }
    let id = match request {
        Request::StreamAudio { stream_id }
        | Request::StreamFinish { stream_id }
        | Request::StreamCancel { stream_id } => stream_id,
        _ => return Err(Error::Engine("unexpected live command".into())),
    };
    let s = slot
        .as_mut()
        .filter(|s| s.id == id)
        .ok_or_else(|| Error::Engine("unknown live session".into()))?;
    if matches!(request, Request::StreamCancel { .. }) {
        *slot = None;
        service.finish_stream().await;
        return Ok(Response::Done);
    }
    let finish = matches!(request, Request::StreamFinish { .. });
    if !finish {
        let samples = frame::bytes_to_samples(&bytes)?;
        if samples.iter().any(|x| !x.is_finite()) {
            return Err(Error::BadAudio("non-finite sample".into()));
        }
        s.pending.extend(samples);
        if s.pending.len() - s.decoded < s.interval && s.pending.len() <= 8 * RATE {
            return Ok(Response::Done);
        }
    }
    let mut preview = String::new();
    if !s.pending.is_empty() {
        let n = if finish {
            s.pending.len()
        } else {
            split_at_quiet_points(&s.pending, RATE as u32, 8.0)[0].len()
        };
        let commit = finish || n < s.pending.len();
        let audio = Audio {
            sample_rate: RATE as u32,
            samples: s.pending[..n].to_vec(),
        };
        if bulbul_engine_core::chunk::has_signal(&audio.samples, audio.sample_rate) {
            let started = std::time::Instant::now();
            let result = service
                .decode_piece(model, &audio, s.language.as_deref(), &s.hotwords, false)
                .await;
            let t = match result {
                Ok(t) => t,
                Err(e) => {
                    *slot = None;
                    service.finish_stream().await;
                    return Err(e);
                }
            };
            if t.language.is_some() {
                s.detected = t.language;
            }
            s.interval = preview_interval(started.elapsed());
            preview = t.text;
        }
        if commit {
            append(&mut s.stable, &preview);
            preview.clear();
            s.pending.drain(..n);
            s.decoded = 0;
        } else {
            s.decoded = n;
        }
    }
    // Leave ample room for JSON escaping inside the protocol frame.
    if s.stable.len() + preview.len() > frame::MAX_JSON_BYTES / 8 {
        *slot = None;
        service.finish_stream().await;
        return Err(Error::Engine(
            "live transcript exceeds the session limit".into(),
        ));
    }
    if finish {
        let response = Response::Transcript {
            text: bulbul_engine_core::text::clean_output(&s.stable),
            language: s.detected.take(),
        };
        *slot = None;
        service.finish_stream().await;
        Ok(response)
    } else {
        Ok(Response::Partial {
            stream_id: id,
            stable: s.stable.clone(),
            preview,
        })
    }
}

#[test]
fn preview_cost_is_bounded() {
    use std::time::Duration;
    assert_eq!(preview_interval(Duration::ZERO), 2 * RATE);
    assert_eq!(preview_interval(Duration::from_secs(1)), 3 * RATE);
    assert_eq!(preview_interval(Duration::from_secs(10)), 5 * RATE);
}
