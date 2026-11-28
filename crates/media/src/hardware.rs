//! Fork only (`videotoolbox` branch): the video decoder `craft_source` makes for a track.
//!
//! With hardware decoding on ([`crate::register_hardware_decoders`]), an H.264 or HEVC track with
//! an `avcC` / `hvcC` record goes through FilmCraft's hardware decoder (VideoToolbox on macOS,
//! Media Foundation on Windows). That decoder turns into FilmCraft's software decoder by itself
//! when the hardware fails mid-stream. Every other track, and every track the hardware declines,
//! stays on `craft_video::TrackDecoder`, as in the official build.

use std::sync::atomic::{AtomicBool, Ordering};

use craft_media::{CodecId, CodecParams};
use craft_video::frame::VideoFrame;
use craft_video::{TrackDecoderOptions, VideoError};

static ENABLED: AtomicBool = AtomicBool::new(false);

/// New decoders try the hardware first, from now on in this process.
pub(crate) fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

/// `craft_video::TrackDecoder`'s interface, as `craft_source` uses it.
pub(crate) struct TrackDecoder {
    inner: Inner,
}

enum Inner {
    Software(craft_video::TrackDecoder),
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    Hardware(hw::Hardware),
}

impl TrackDecoder {
    #[cfg(test)]
    pub(crate) fn new(params: &CodecParams) -> Result<TrackDecoder, VideoError> {
        Self::with_options(params, TrackDecoderOptions::default())
    }

    pub(crate) fn with_options(params: &CodecParams, options: TrackDecoderOptions) -> Result<TrackDecoder, VideoError> {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if ENABLED.load(Ordering::Relaxed)
            && let Some(hardware) = hw::Hardware::open(params, options.draft)
        {
            return Ok(TrackDecoder { inner: Inner::Hardware(hardware) });
        }
        craft_video::TrackDecoder::with_options(params, options).map(|d| TrackDecoder { inner: Inner::Software(d) })
    }

    pub(crate) fn codec(&self) -> CodecId {
        match &self.inner {
            Inner::Software(d) => d.codec(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Inner::Hardware(d) => d.codec,
        }
    }

    pub(crate) fn draft(&self) -> bool {
        match &self.inner {
            Inner::Software(d) => d.draft(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Inner::Hardware(d) => d.draft,
        }
    }

    pub(crate) fn set_draft(&mut self, on: bool) {
        match &mut self.inner {
            Inner::Software(d) => d.set_draft(on),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Inner::Hardware(d) => {
                d.dec.set_draft(on);
                d.draft = on;
            }
        }
    }

    pub(crate) fn decode(&mut self, packet: &[u8], pts: i64) -> Result<Vec<VideoFrame>, VideoError> {
        match &mut self.inner {
            Inner::Software(d) => d.decode(packet, pts),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Inner::Hardware(d) => d.decode(packet, pts),
        }
    }

    pub(crate) fn flush(&mut self) -> Result<Vec<VideoFrame>, VideoError> {
        match &mut self.inner {
            Inner::Software(d) => d.flush(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Inner::Hardware(d) => d.flush(),
        }
    }

    pub(crate) fn reset(&mut self) -> Result<(), VideoError> {
        match &mut self.inner {
            Inner::Software(d) => d.reset(),
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            Inner::Hardware(d) => {
                d.dec.reset();
                Ok(())
            }
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod hw {
    use std::sync::Arc;

    use craft_media::bitstream::unescape_rbsp;
    use craft_media::isobmff::{AvcConfig, HevcConfig, SampleEntry};
    use craft_media::{CodecId, CodecParams};
    use craft_video::VideoError;
    use craft_video::frame::{ColorFamily, ColorTags, Plane, Samples, Subsampling, VideoFrame};
    use filmcraft_codecs::{DecodedFrame, VideoDecoder};
    use filmcraft_frame::{Chroma, PixelData};

    pub(super) struct Hardware {
        pub(super) dec: Box<dyn VideoDecoder>,
        pub(super) codec: CodecId,
        pub(super) draft: bool,
        /// What the software decoder reports for every picture: the SPS's VUI.
        color: ColorTags,
        sar: Option<(u32, u32)>,
    }

    impl Hardware {
        /// `None` when the track is not H.264 / HEVC with a parameter-set record, or the hardware
        /// declines it (FilmCraft logs why).
        pub(super) fn open(params: &CodecParams, draft: bool) -> Option<Hardware> {
            let (w, h) = (u16::try_from(params.width?).ok()?, u16::try_from(params.height?).ok()?);
            let (entry, vui) = match params.codec {
                CodecId::H264 => {
                    let cfg = AvcConfig::parse(&params.extradata).ok()?;
                    let vui = h264_vui(&cfg);
                    (SampleEntry::avc(cfg, w, h), vui)
                }
                CodecId::Hevc => {
                    let cfg = HevcConfig::parse(&params.extradata).ok()?;
                    let vui = hevc_vui(&cfg);
                    (SampleEntry::hevc(cfg, w, h), vui)
                }
                _ => return None,
            };
            #[cfg(target_os = "macos")]
            let mut dec = filmcraft_platform::videotoolbox_factory(&entry)?.ok()?;
            #[cfg(target_os = "windows")]
            let mut dec = filmcraft_platform::media_foundation_factory(&entry)?.ok()?;
            dec.set_draft(draft);
            log::info!("{}: hardware decoding a {}x{} track", dec.name(), w, h);
            let (color, sar) = vui;
            Some(Hardware { dec, codec: params.codec, draft, color, sar })
        }

        pub(super) fn decode(&mut self, packet: &[u8], pts: i64) -> Result<Vec<VideoFrame>, VideoError> {
            let frames = self.dec.decode(packet, pts).map_err(|e| VideoError::Malformed(e.to_string()))?;
            frames.into_iter().map(|f| self.frame(f)).collect()
        }

        pub(super) fn flush(&mut self) -> Result<Vec<VideoFrame>, VideoError> {
            self.dec.flush().into_iter().map(|f| self.frame(f)).collect()
        }

        fn frame(&self, d: DecodedFrame) -> Result<VideoFrame, VideoError> {
            let f = d.frame;
            let (w, h) = (f.width, f.height);
            let sub = |c: Chroma| match c {
                Chroma::C420 => Subsampling::S420,
                Chroma::C422 => Subsampling::S422,
                Chroma::C444 => Subsampling::S444,
            };
            let (subsampling, planes, alpha) = match f.data {
                PixelData::Yuv8 { planes: [y, u, v], chroma, alpha } => {
                    let s = sub(chroma);
                    let (cw, ch) = s.chroma_size(w, h);
                    let p = |pw: u32, ph: u32, data: Arc<Vec<u8>>| Plane::new(pw, ph, pw as usize, 8, Samples::U8(Arc::unwrap_or_clone(data)));
                    (s, vec![p(w, h, y)?, p(cw, ch, u)?, p(cw, ch, v)?], alpha.map(|a| p(w, h, a)).transpose()?)
                }
                PixelData::Yuv16 { planes: [y, u, v], chroma, bits, alpha } => {
                    let s = sub(chroma);
                    let (cw, ch) = s.chroma_size(w, h);
                    let bits = u8::try_from(bits).map_err(|_| VideoError::Malformed(format!("{bits}-bit hardware picture")))?;
                    let p = |pw: u32, ph: u32, data: Arc<Vec<u16>>| Plane::new(pw, ph, pw as usize, bits, Samples::U16(Arc::unwrap_or_clone(data)));
                    (s, vec![p(w, h, y)?, p(cw, ch, u)?, p(cw, ch, v)?], alpha.map(|a| p(w, h, a)).transpose()?)
                }
                PixelData::Rgba8(_) | PixelData::RgbaF32(_) => return Err(VideoError::Unsupported("RGB picture from the hardware decoder".into())),
            };
            let mut out = VideoFrame::new(w, h, ColorFamily::YCbCr, subsampling, planes, alpha)?;
            out.color = self.color;
            out.pts = Some(d.pts);
            out.sar = self.sar;
            out.draft = d.draft;
            Ok(out)
        }
    }

    // shortcut: tags come from the record's first SPS; a stream that switches SPS in-band to other
    // VUI colours keeps the first one's. Read the active SPS per picture if such footage turns up.
    fn tags(full_range: bool, primaries: u8, transfer: u8, matrix: u8, sar: (u16, u16)) -> (ColorTags, Option<(u32, u32)>) {
        let sar = (sar.0 != 0 && sar.1 != 0).then_some((u32::from(sar.0), u32::from(sar.1)));
        (ColorTags { primaries, transfer, matrix, full_range }, sar)
    }

    fn h264_vui(cfg: &AvcConfig) -> (ColorTags, Option<(u32, u32)>) {
        use craft_video::h264::decode::params::{Sps, Vui};
        let sps = cfg.sps.iter().find(|n| n.first().is_some_and(|h| h & 0x1f == 7)).and_then(|n| Sps::parse(&unescape_rbsp(n.get(1..)?)).ok());
        let v = sps.and_then(|s| s.vui).unwrap_or_else(Vui::default);
        tags(v.full_range, v.colour_primaries, v.transfer_characteristics, v.matrix_coefficients, v.sar)
    }

    fn hevc_vui(cfg: &HevcConfig) -> (ColorTags, Option<(u32, u32)>) {
        use craft_video::hevc::decode::params::{Sps, Vui};
        let sps = cfg
            .arrays
            .iter()
            .flat_map(|a| &a.nalus)
            .find(|n| n.first().is_some_and(|h| (h >> 1) & 0x3f == 33))
            .and_then(|n| Sps::parse(&unescape_rbsp(n.get(2..)?)).ok());
        let v = sps.and_then(|s| s.vui).unwrap_or_else(Vui::default);
        tags(v.full_range, v.colour_primaries, v.transfer_characteristics, v.matrix_coefficients, v.sar)
    }

    #[cfg(test)]
    #[cfg(target_os = "macos")]
    mod tests {
        use super::*;

        /// A short H.264 stream from the software encoder, with its `avcC`.
        fn h264_clip(w: u32, h: u32) -> (Vec<u8>, Vec<(Vec<u8>, i64)>) {
            let mut cfg = craft_video::h264::EncoderConfig::new(w, h, 30, 1);
            cfg.format = craft_video::h264::PacketFormat::LengthPrefixed;
            cfg.aud = false;
            cfg.keyint = 4;
            cfg.color = craft_video::h264::ColorConfig { primaries: 1, transfer: 1, matrix: 1, full_range: false };
            let mut enc = craft_video::h264::Encoder::new(cfg).unwrap();
            let (wu, hu, cw) = (w as usize, h as usize, (w as usize).div_ceil(2));
            let mut packets = vec![];
            for k in 0..8u8 {
                let y: Vec<u8> = (0..wu * hu).map(|i| ((i % wu) as u8).wrapping_add(k.wrapping_mul(9))).collect();
                let u: Vec<u8> = (0..cw * hu.div_ceil(2)).map(|i| (i % 200) as u8).collect();
                let v = vec![128u8.wrapping_add(k); u.len()];
                let frame = craft_video::h264::YuvFrame { y: &y, u: &u, v: &v, y_stride: wu, uv_stride: cw };
                packets.extend(enc.try_encode(&frame, i64::from(k)).unwrap());
            }
            packets.extend(enc.flush());
            (enc.avcc(), packets.into_iter().map(|p| (p.data, p.pts)).collect())
        }

        #[test]
        fn hardware_pictures_match_the_software_decoder() {
            let (w, h) = (176, 144);
            let (avcc, packets) = h264_clip(w, h);
            let params = CodecParams::new(CodecId::H264).with_extradata(avcc).with_size(w, h);
            let opened = Hardware::open(&params, false);
            // a machine or VM without a hardware decoder declines, which is the software path
            if !filmcraft_platform::videotoolbox::hardware_available(filmcraft_codecs::hw::NalCodec::H264) {
                return;
            }
            let mut hw = opened.expect("VideoToolbox has an H.264 decoder but declined the track");
            let mut sw = craft_video::TrackDecoder::new(&params).unwrap();
            let mut hard: Vec<VideoFrame> = packets.iter().flat_map(|(p, t)| hw.decode(p, *t).unwrap()).collect();
            hard.extend(hw.flush().unwrap());
            let mut soft: Vec<VideoFrame> = packets.iter().flat_map(|(p, t)| sw.decode(p, *t).unwrap()).collect();
            soft.extend(sw.flush().unwrap());
            assert_eq!(hard.len(), soft.len());
            assert!(!hard.is_empty());
            for (a, b) in hard.iter().zip(&soft) {
                assert_eq!((a.width(), a.height(), a.subsampling(), a.pts, a.sar, a.color), (b.width(), b.height(), b.subsampling(), b.pts, b.sar, b.color));
                assert!(a.planes().iter().zip(b.planes()).all(|(p, q)| p.samples() == q.samples()), "pts {:?} differs", a.pts);
            }
        }
    }
}
