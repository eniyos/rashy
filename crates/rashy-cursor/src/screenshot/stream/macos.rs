//! ScreenCaptureKit `SCStream` backend for the newest-frame cache.
//!
//! Streams the main display at its logical point resolution (capped by the caller) as BGRA via a
//! single `SCStreamOutput` on a dedicated dispatch queue. Frame status comes from the sample
//! buffer attachments: `Complete` publishes pixels, `Idle` confirms the cached frame is still
//! current, everything else is ignored.
use super::{
    confirm_latest, is_starting, on_stream_failed, on_stream_started, on_stream_stopped,
    publish_frame, Bounds,
};
use crate::screenshot::can_record_screen;
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass};
use objc2_core_foundation::{CFDictionary, CFNumber, CFNumberType};
use objc2_core_graphics::{kCGColorSpaceSRGB, CGDisplayBounds, CGMainDisplayID};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    kCVPixelFormatType_32BGRA, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCCaptureResolutionType, SCContentFilter, SCFrameStatus, SCShareableContent, SCStream,
    SCStreamConfiguration, SCStreamDelegate, SCStreamFrameInfo, SCStreamFrameInfoStatus,
    SCStreamOutput, SCStreamOutputType,
};
use std::ffi::c_void;

pub(super) struct ActiveStream {
    stream: Retained<SCStream>,
    output: Retained<StreamOutput>,
    queue: DispatchRetained<DispatchQueue>,
}

// SCStream and the output handler are documented as usable from arbitrary threads; our wrapper
// only touches these handles under the cache mutex and teardown is serialized by the caller.
unsafe impl Send for ActiveStream {}

impl ActiveStream {
    pub(super) fn stop(self) {
        let ActiveStream { stream, output, queue } = self;
        let keep_alive = stream.clone();
        unsafe {
            let _ = stream.removeStreamOutput_type_error(
                ProtocolObject::from_ref(&*output),
                SCStreamOutputType::Screen,
            );
            let done = RcBlock::new(move |_error: *mut NSError| {
                let _ = &keep_alive;
            });
            stream.stopCaptureWithCompletionHandler(Some(&done));
        }
        drop(queue);
        drop(output);
        drop(stream);
    }
}

pub(super) fn supported() -> bool {
    true
}

pub(super) fn screen_recording_available() -> bool {
    can_record_screen()
}

pub(super) fn main_display_bounds() -> Option<Bounds> {
    let r = CGDisplayBounds(CGMainDisplayID());
    let (w, h) = (r.size.width as i32, r.size.height as i32);
    if w <= 0 || h <= 0 {
        return None;
    }
    let (l, t) = (r.origin.x as i32, r.origin.y as i32);
    Some((l, t, l + w, t + h))
}

struct OutputIvars {
    generation: u64,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and this class has no Drop impl.
    #[unsafe(super(NSObject))]
    #[name = "RashyScreenStreamOutput"]
    #[ivars = OutputIvars]
    struct StreamOutput;

    unsafe impl NSObjectProtocol for StreamOutput {}

    unsafe impl SCStreamOutput for StreamOutput {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn did_output(
            &self,
            _stream: &SCStream,
            sample_buffer: &CMSampleBuffer,
            r#type: SCStreamOutputType,
        ) {
            if r#type != SCStreamOutputType::Screen {
                return;
            }
            autoreleasepool(|_| {
                handle_sample_buffer(self.ivars().generation, sample_buffer);
            });
        }
    }

    unsafe impl SCStreamDelegate for StreamOutput {
        #[unsafe(method(stream:didStopWithError:))]
        fn did_stop(&self, _stream: &SCStream, error: &NSError) {
            let reason = format!("stream stopped: {}", error.localizedDescription());
            on_stream_stopped(self.ivars().generation, reason);
        }
    }
);

impl StreamOutput {
    fn new(generation: u64) -> Retained<Self> {
        let this = Self::alloc().set_ivars(OutputIvars { generation });
        unsafe { msg_send![super(this), init] }
    }
}

pub(super) fn start(generation: u64, width: u32, height: u32, fps: u32) {
    let done = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
        autoreleasepool(|_| {
            let content = unsafe { Retained::retain(content) };
            match content {
                Some(content) => start_with_content(generation, content, width, height, fps),
                None => {
                    let detail = unsafe { error.as_ref() }
                        .map_or_else(|| "unknown error".to_string(), |e| e.localizedDescription().to_string());
                    on_stream_failed(
                        generation,
                        format!("ScreenCaptureKit could not list displays: {detail}"),
                    );
                }
            }
        });
    });
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&done) };
}

fn start_with_content(
    generation: u64,
    content: Retained<SCShareableContent>,
    width: u32,
    height: u32,
    fps: u32,
) {
    if !is_starting(generation) {
        return;
    }
    let main_id = CGMainDisplayID();
    let display = unsafe { content.displays() }
        .iter()
        .find(|display| unsafe { display.displayID() } == main_id);
    let Some(display) = display else {
        on_stream_failed(generation, "the main display is not offered for capture".to_string());
        return;
    };
    let filter = unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            &display,
            &NSArray::new(),
        )
    };
    let config = unsafe { SCStreamConfiguration::new() };
    unsafe {
        config.setWidth(width as usize);
        config.setHeight(height as usize);
        config.setMinimumFrameInterval(CMTime::new(1, fps.max(1) as i32));
        config.setPixelFormat(kCVPixelFormatType_32BGRA);
        config.setShowsCursor(false);
        config.setScalesToFit(true);
        config.setCaptureResolution(SCCaptureResolutionType::Nominal);
        config.setQueueDepth(3);
        config.setCapturesAudio(false);
        config.setColorSpaceName(kCGColorSpaceSRGB);
    }
    let output = StreamOutput::new(generation);
    let queue = DispatchQueue::new("rashy.screen-stream", None);
    let stream = unsafe {
        SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &filter,
            &config,
            Some(ProtocolObject::from_ref(&*output)),
        )
    };
    if let Err(error) = unsafe {
        stream.addStreamOutput_type_sampleHandlerQueue_error(
            ProtocolObject::from_ref(&*output),
            SCStreamOutputType::Screen,
            Some(&*queue),
        )
    } {
        on_stream_failed(
            generation,
            format!("SCStream could not add its output: {}", error.localizedDescription()),
        );
        return;
    }
    let stream_for_start = stream.clone();
    let output_for_start = output.clone();
    let queue_for_start = queue.clone();
    let started = RcBlock::new(move |error: *mut NSError| {
        autoreleasepool(|_| {
            if let Some(error) = unsafe { error.as_ref() } {
                let detail = error.localizedDescription().to_string();
                on_stream_failed(generation, format!("SCStream failed to start: {detail}"));
                unsafe {
                    let _ = stream_for_start.removeStreamOutput_type_error(
                        ProtocolObject::from_ref(&*output_for_start),
                        SCStreamOutputType::Screen,
                    );
                }
                let keep_alive = stream_for_start.clone();
                let done = RcBlock::new(move |_error: *mut NSError| {
                    let _ = &keep_alive;
                });
                unsafe { stream_for_start.stopCaptureWithCompletionHandler(Some(&done)) };
                let _ = &queue_for_start;
            } else {
                on_stream_started(
                    generation,
                    ActiveStream {
                        stream: stream_for_start.clone(),
                        output: output_for_start.clone(),
                        queue: queue_for_start.clone(),
                    },
                );
            }
        });
    });
    unsafe { stream.startCaptureWithCompletionHandler(Some(&started)) };
}

fn handle_sample_buffer(generation: u64, sample: &CMSampleBuffer) {
    let Some(status) = frame_status(sample) else {
        return;
    };
    let status = SCFrameStatus(status);
    if status == SCFrameStatus::Idle {
        confirm_latest(generation);
        return;
    }
    if status != SCFrameStatus::Complete {
        return;
    }
    if !unsafe { sample.is_valid() } {
        return;
    }
    let Some(buffer) = (unsafe { sample.image_buffer() }) else {
        return;
    };
    if CVPixelBufferGetPixelFormatType(&buffer) != kCVPixelFormatType_32BGRA {
        return;
    }
    let width = CVPixelBufferGetWidth(&buffer);
    let height = CVPixelBufferGetHeight(&buffer);
    if width == 0 || height == 0 || width > 16_384 || height > 16_384 {
        return;
    }
    let pts = unsafe { sample.presentation_time_stamp() };
    let secs = unsafe { pts.seconds() };
    let pts_ns = if secs.is_finite() && secs > 0.0 { (secs * 1e9) as u64 } else { 0 };
    if unsafe { CVPixelBufferLockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly) } != 0 {
        return;
    }
    let base = CVPixelBufferGetBaseAddress(&buffer);
    let bytes_per_row = CVPixelBufferGetBytesPerRow(&buffer);
    let row_bytes = width * 4;
    if !base.is_null() && bytes_per_row >= row_bytes {
        let src = base as *const u8;
        publish_frame(generation, width as u32, height as u32, pts_ns, |dst| {
            for y in 0..height {
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        src.add(y * bytes_per_row),
                        dst.as_mut_ptr().add(y * row_bytes),
                        row_bytes,
                    );
                }
            }
        });
    }
    unsafe { CVPixelBufferUnlockBaseAddress(&buffer, CVPixelBufferLockFlags::ReadOnly) };
}

fn frame_status(sample: &CMSampleBuffer) -> Option<isize> {
    unsafe {
        let attachments = sample.sample_attachments_array(false)?;
        if attachments.count() == 0 {
            return None;
        }
        let dict = &*(attachments.value_at_index(0) as *const CFDictionary);
        let key = SCStreamFrameInfoStatus as *const SCStreamFrameInfo as *const c_void;
        let value = dict.value(key);
        if value.is_null() {
            return None;
        }
        let number = &*(value as *const CFNumber);
        let mut status: i64 = 0;
        let ok = number.value(CFNumberType::SInt64Type, (&mut status as *mut i64).cast());
        ok.then_some(status as isize)
    }
}
