//! 手动录音与语音转写。录音、网络请求和 whisper.cpp 均在后台线程运行。
use super::*;
use mochi_core::ai::voice::{TranscriptionBackend, MAX_RECORDING_SECONDS};
use mochi_core::foundation::work_pool;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{mpsc, Arc},
    thread::JoinHandle,
};

#[derive(Default)]
pub(super) struct State {
    capture: Option<RecorderTask>,
    backend: Option<TranscriptionBackend>,
    transcription: Option<mpsc::Receiver<std::result::Result<String, String>>>,
    model_download: Option<mpsc::Receiver<std::result::Result<PathBuf, String>>>,
    pending_text: VecDeque<String>,
    recording_destination: Option<VoiceDestination>,
    pending_send: Option<VoiceSendContext>,
    ready_to_send: bool,
    timer_armed: bool,
}

#[derive(PartialEq)]
struct VoiceDestination {
    workspace: Option<PathBuf>,
    session: Option<String>,
    provider: Option<(String, String, String, String)>,
}

#[derive(PartialEq)]
struct VoiceSendContext {
    destination: VoiceDestination,
    draft: String,
    files: Vec<PathBuf>,
    images: Vec<String>,
    selections: Vec<serde_json::Value>,
}

impl State {
    pub(super) fn has_pending_work(&self) -> bool {
        self.capture.is_some()
            || self.transcription.is_some()
            || self.model_download.is_some()
            || !self.pending_text.is_empty()
            || self.ready_to_send
    }

    pub(super) fn take_timer_request(&mut self) -> bool {
        if self.timer_armed || !self.has_pending_work() {
            return false;
        }
        self.timer_armed = true;
        true
    }
}

impl App {
    fn voice_destination(&self) -> VoiceDestination {
        VoiceDestination {
            workspace: self
                .shell
                .workspace()
                .map(|workspace| workspace.root.clone()),
            session: self
                .ai
                .panel
                .active
                .as_ref()
                .map(|session| session.id.clone()),
            provider: mochi_core::ai::providers::selected(&self.settings).map(|provider| {
                (
                    provider.id,
                    provider.protocol,
                    provider.base_url,
                    provider.model,
                )
            }),
        }
    }

    fn voice_send_context(&self) -> VoiceSendContext {
        VoiceSendContext {
            destination: self.voice_destination(),
            draft: self.ai.panel.input.text().to_owned(),
            files: self.ai.panel.pending_files.clone(),
            images: self.ai.panel.pending_images.clone(),
            selections: self.ai.panel.pending_selections.clone(),
        }
    }

    fn voice_setting(&self, key: &str) -> Option<app_settings::SettingValue> {
        app_settings::descriptor(key).map(|descriptor| self.app_settings.read(descriptor))
    }

    fn voice_setting_text(&self, key: &str, fallback: &str) -> String {
        match self.voice_setting(key) {
            Some(app_settings::SettingValue::Text(value)) if !value.trim().is_empty() => {
                value.trim().to_owned()
            }
            _ => fallback.to_owned(),
        }
    }

    pub(super) fn voice_enabled(&self) -> bool {
        matches!(
            self.voice_setting("ai.voice.enabled"),
            Some(app_settings::SettingValue::Bool(true))
        )
    }

    pub(super) fn sync_voice_enabled(&mut self) {
        let enabled = self.voice_enabled();
        self.ai.panel.voice_enabled = enabled;
        self.ai.panel.voice_reduce_motion = !platform::client_area_animations_enabled();
        if !enabled && self.ai.panel.voice_recording {
            self.cancel_voice_input();
        }
    }

    fn voice_model_id(&self) -> String {
        self.voice_setting_text("ai.voice.local_model", "base")
    }

    fn voice_cache_dir() -> PathBuf {
        if mochi_core::distribution::is_store() {
            return mochi_core::distribution::store_data_dir().join("cache/whisper.cpp");
        }
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("APPDATA"))
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join("mochi").join("cache").join("whisper.cpp")
    }

    fn voice_backend(&self) -> std::result::Result<TranscriptionBackend, String> {
        match self
            .voice_setting_text("ai.voice.provider", "local")
            .as_str()
        {
            "cloud" => {
                let url = self.voice_setting_text("ai.voice.url", "");
                let model = self.voice_setting_text("ai.voice.model", "");
                let api_key = self.voice_setting_text("ai.voice.api_key", "");
                if url.is_empty() || model.is_empty() || api_key.is_empty() {
                    return Err(mochi_i18n::text(
                        "app.ai.voice.backend.cloud_configuration_missing",
                    )
                    .into());
                }
                Ok(TranscriptionBackend::Cloud {
                    url,
                    model,
                    api_key,
                })
            }
            "local" => {
                let model_id = self.voice_model_id();
                let model =
                    mochi_core::ai::voice::model_cache_path(&Self::voice_cache_dir(), &model_id)
                        .map_err(|error| error.to_string())?;
                if !model.is_file() {
                    return Err(mochi_i18n::message(
                        "app.ai.voice.backend.local_model_not_downloaded",
                        &[("model", model_id)],
                    ));
                }
                Ok(TranscriptionBackend::Local {
                    executable: PathBuf::from(
                        self.voice_setting_text("ai.voice.whisper_cli", "whisper-cli"),
                    ),
                    model,
                })
            }
            _ => Err(mochi_i18n::text("app.ai.voice.backend.invalid_provider").into()),
        }
    }

    /// 命令、F8 和现有麦克风按钮共用同一个录音控制器。
    pub(super) fn toggle_voice_from_command(&mut self) {
        self.toggle_voice_input();
    }

    pub(super) fn toggle_voice_input(&mut self) {
        self.sync_voice_enabled();
        if self.ai.voice.capture.is_some() {
            if self.ai.panel.voice_recording {
                let context = self.voice_send_context();
                self.ai.voice.pending_send = (self.ai.voice.recording_destination.as_ref()
                    == Some(&context.destination))
                .then_some(context);
                if let Some(capture) = self.ai.voice.capture.as_ref() {
                    capture.stop();
                }
                self.ai.panel.voice_recording = false;
                self.ai.panel.voice_busy = true;
                self.ai.panel.voice_status =
                    mochi_i18n::text("app.ai.voice.status.recording_stopped_transcribing").into();
            } else {
                self.ai.panel.voice_status =
                    mochi_i18n::text("app.ai.voice.status.stopping_recording").into();
            }
            self.invalidate_main();
            return;
        }
        if self.ai.voice.transcription.is_some() || self.ai.voice.model_download.is_some() {
            return;
        }
        if !self.ai.voice.pending_text.is_empty() || self.ai.voice.ready_to_send {
            return;
        }
        // A fresh voice action must be able to show its own status above the composer.
        self.ai.panel.error.clear();
        if !self.voice_enabled() {
            self.ai.panel.voice_status =
                mochi_i18n::text("app.ai.voice.status.enable_voice_first").into();
            self.ai.panel.voice_enabled = false;
            self.invalidate_main();
            return;
        }
        let backend = match self.voice_backend() {
            Ok(backend) => backend,
            Err(error) => {
                self.ai.panel.voice_status = error;
                self.ai.panel.voice_busy = false;
                self.invalidate_main();
                return;
            }
        };
        match RecorderTask::start() {
            Ok(capture) => {
                self.ai.voice.capture = Some(capture);
                self.ai.voice.backend = Some(backend);
                self.ai.voice.recording_destination = Some(self.voice_destination());
                self.ai.voice.pending_send = None;
                self.ai.panel.voice_recording = true;
                self.ai.panel.voice_busy = false;
                self.ai.panel.voice_animation_phase = 0;
                self.ai.panel.voice_status = mochi_i18n::message(
                    "app.ai.voice.status.recording",
                    &[
                        ("source", String::new()),
                        ("minutes", (MAX_RECORDING_SECONDS / 60).to_string()),
                    ],
                );
            }
            Err(error) => {
                self.ai.panel.voice_recording = false;
                self.ai.panel.voice_busy = false;
                self.ai.panel.voice_status = error;
            }
        }
        self.invalidate_main();
    }

    pub(super) fn cancel_voice_input(&mut self) {
        self.ai.voice.pending_send = None;
        self.ai.voice.ready_to_send = false;
        if let Some(capture) = self.ai.voice.capture.as_ref() {
            capture.cancel();
            self.ai.panel.voice_recording = false;
            self.ai.panel.voice_busy = false;
            self.ai.panel.voice_status =
                mochi_i18n::text("app.ai.voice.status.cancelling_recording").into();
        }
        self.invalidate_main();
    }

    pub(super) fn download_voice_model(&mut self) {
        if self.ai.voice.model_download.is_some() {
            return;
        }
        if self.ai.voice.capture.is_some() || self.ai.voice.transcription.is_some() {
            self.ai.panel.voice_status =
                mochi_i18n::text("app.ai.voice.status.finish_current_task_first").into();
            self.invalidate_main();
            return;
        }
        let model_id = self.voice_model_id();
        let worker_model_id = model_id.clone();
        let cache = Self::voice_cache_dir();
        let (tx, rx) = mpsc::channel();
        match work_pool::background().spawn(move || {
            let result = mochi_core::ai::voice::download_model(&cache, &worker_model_id)
                .map_err(|error| error.to_string());
            let _ = tx.send(result);
        }) {
            Ok(_) => {
                self.ai.voice.model_download = Some(rx);
                self.ai.panel.voice_model_downloading = true;
                self.ai.panel.voice_status = mochi_i18n::message(
                    "app.ai.voice.status.downloading_model",
                    &[("model", model_id)],
                );
            }
            Err(error) => {
                self.ai.panel.voice_model_downloading = false;
                self.ai.panel.voice_status = mochi_i18n::message(
                    "app.ai.voice.status.model_download_start_failed",
                    &[("error", error.to_string())],
                );
            }
        }
        self.invalidate_main();
    }

    pub(super) fn poll_voice_input(&mut self) {
        self.ai.voice.timer_armed = false;
        self.sync_voice_enabled();
        if (self.ai.panel.voice_recording || self.ai.panel.voice_busy)
            && !self.ai.panel.voice_reduce_motion
        {
            self.ai.panel.voice_animation_phase =
                self.ai.panel.voice_animation_phase.wrapping_add(1) % 16;
        } else {
            self.ai.panel.voice_animation_phase = 0;
        }

        let capture_result = self
            .ai
            .voice
            .capture
            .as_mut()
            .and_then(RecorderTask::try_take_result);
        if let Some(result) = capture_result {
            self.ai.voice.capture.take();
            self.ai.voice.recording_destination = None;
            self.ai.panel.voice_recording = false;
            match result {
                Ok(Some(samples)) if !samples.is_empty() => {
                    let wav = mochi_core::ai::voice::encode_wav(&samples)
                        .map_err(|error| error.to_string());
                    match wav {
                        Ok(wav) => self.start_voice_transcription(wav),
                        Err(error) => {
                            self.ai.voice.backend = None;
                            self.ai.panel.voice_busy = false;
                            self.ai.panel.voice_status = error;
                        }
                    }
                }
                Ok(Some(_)) => {
                    self.ai.voice.backend = None;
                    self.ai.panel.voice_busy = false;
                    self.ai.panel.voice_status =
                        mochi_i18n::text("app.ai.voice.status.no_audio").into();
                }
                Ok(None) => {
                    self.ai.voice.backend = None;
                    self.ai.panel.voice_busy = false;
                    self.ai.panel.voice_status =
                        mochi_i18n::text("app.ai.voice.status.recording_cancelled").into();
                }
                Err(error) => {
                    self.ai.voice.backend = None;
                    self.ai.panel.voice_busy = false;
                    self.ai.panel.voice_status = error;
                }
            }
            if self.ai.voice.transcription.is_none() {
                self.ai.voice.pending_send = None;
            }
        }

        let transcription =
            self.ai
                .voice
                .transcription
                .as_ref()
                .and_then(|rx| match rx.try_recv() {
                    Ok(result) => Some(result),
                    Err(mpsc::TryRecvError::Disconnected) => Some(Err(mochi_i18n::text(
                        "app.ai.voice.status.transcription_worker_stopped",
                    )
                    .into())),
                    Err(mpsc::TryRecvError::Empty) => None,
                });
        if let Some(result) = transcription {
            self.ai.voice.transcription.take();
            self.ai.voice.backend = None;
            self.ai.panel.voice_busy = false;
            self.ai.voice.pending_send = match result {
                Ok(text) if !text.trim().is_empty() => {
                    self.ai.voice.pending_text.push_back(text.trim().to_owned());
                    self.ai.panel.voice_status =
                        mochi_i18n::text("app.ai.voice.status.transcription_filling_input").into();
                    self.ai.voice.pending_send.take()
                }
                Ok(_) => {
                    self.ai.panel.voice_status =
                        mochi_i18n::text("app.ai.voice.status.transcription_empty").into();
                    None
                }
                Err(error) => {
                    self.ai.panel.voice_status = mochi_i18n::message(
                        "app.ai.voice.status.transcription_failed",
                        &[("error", error)],
                    );
                    None
                }
            };
        }

        let download = self
            .ai
            .voice
            .model_download
            .as_ref()
            .and_then(|rx| match rx.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(mochi_i18n::text(
                    "app.ai.voice.status.model_download_worker_stopped",
                )
                .into())),
                Err(mpsc::TryRecvError::Empty) => None,
            });
        if let Some(result) = download {
            self.ai.voice.model_download.take();
            self.ai.panel.voice_model_downloading = false;
            self.ai.panel.voice_status = match result {
                Ok(path) => mochi_i18n::message(
                    "app.ai.voice.status.local_model_ready",
                    &[(
                        "model",
                        path.file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    )],
                ),
                Err(error) => mochi_i18n::message(
                    "app.ai.voice.status.model_download_failed",
                    &[("error", error)],
                ),
            };
        }

        if !self.ai.voice.pending_text.is_empty()
            && self.ai.panel.input.buffer.composition().is_none()
        {
            let context = self.voice_send_context();
            let send = self
                .ai
                .voice
                .pending_send
                .take()
                .is_some_and(|pending| pending == context);
            drain_pending_transcriptions(&mut self.ai.voice.pending_text, &mut self.ai.panel.input);
            self.ai.voice.ready_to_send = send;
            self.ai.panel.voice_status = if send {
                mochi_i18n::text("app.ai.voice.status.transcription_sending")
            } else {
                mochi_i18n::text("app.ai.voice.status.transcription_ready_review")
            }
            .into();
            // 转写属于发起录音的控制器；后台结果不改变当前键盘目标。
            self.invalidate_main();
        }
    }

    pub(super) fn dispatch_pending_voice_send(&mut self, hwnd: HWND) {
        if !std::mem::take(&mut self.ai.voice.ready_to_send) {
            return;
        }
        if self.ai.panel.is_streaming() || self.ai_generation_active() {
            self.ai.panel.voice_status =
                mochi_i18n::text("app.ai.voice.status.send_after_current_task").into();
            return;
        }
        self.ai_send_transcription(hwnd);
        self.ai.panel.voice_status = if self.ai.panel.input.text().is_empty() {
            mochi_i18n::text("app.ai.voice.status.voice_sent")
        } else {
            mochi_i18n::text("app.ai.voice.status.transcription_ready_review")
        }
        .into();
    }

    fn start_voice_transcription(&mut self, wav: Vec<u8>) {
        let Some(backend) = self.ai.voice.backend.clone() else {
            self.ai.panel.voice_busy = false;
            self.ai.panel.voice_status =
                mochi_i18n::text("app.ai.voice.status.backend_invalid_retry").into();
            return;
        };
        let (tx, rx) = mpsc::channel();
        let spawned = work_pool::interactive().spawn(move || {
            let result = mochi_core::ai::voice::transcribe(&wav, &backend)
                .map_err(|error| error.to_string());
            let _ = tx.send(result);
        });
        match spawned {
            Ok(_) => {
                self.ai.voice.transcription = Some(rx);
                self.ai.panel.voice_busy = true;
                self.ai.panel.voice_status =
                    mochi_i18n::text("app.ai.voice.status.transcribing").into();
            }
            Err(error) => {
                self.ai.voice.backend = None;
                self.ai.panel.voice_busy = false;
                self.ai.panel.voice_status = mochi_i18n::message(
                    "app.ai.voice.status.transcription_worker_start_failed",
                    &[("error", error.to_string())],
                );
            }
        }
    }
}

/// 将结果追加到共享 composer 末尾，保留用户已经输入的文字和光标以外的内容。
/// 输入法组合期间不改缓冲区；调用方先将文本排队，待组合提交后再插入。
fn append_transcription(input: &mut TextField, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let current = input.text();
    let separator = if current.is_empty() || current.ends_with([' ', '\n', '\t']) {
        ""
    } else {
        "\n"
    };
    input.buffer.set_cursor(current.len(), false);
    input.buffer.insert(&format!("{separator}{text}"));
}

fn drain_pending_transcriptions(pending: &mut VecDeque<String>, input: &mut TextField) -> usize {
    if input.buffer.composition().is_some() {
        return 0;
    }
    let mut inserted = 0;
    while let Some(text) = pending.pop_front() {
        append_transcription(input, &text);
        inserted += 1;
    }
    inserted
}

struct RecorderTask {
    stop: Arc<EventHandle>,
    cancel: Arc<EventHandle>,
    rx: mpsc::Receiver<std::result::Result<Option<Vec<i16>>, String>>,
    join: Option<JoinHandle<()>>,
}

impl RecorderTask {
    fn start() -> std::result::Result<Self, String> {
        #[cfg(windows)]
        {
            let stop = Arc::new(EventHandle::create(true).map_err(|error| error.to_string())?);
            let cancel = Arc::new(EventHandle::create(true).map_err(|error| error.to_string())?);
            let stop_worker = Arc::clone(&stop);
            let cancel_worker = Arc::clone(&cancel);
            let (tx, rx) = mpsc::channel();
            let join = std::thread::Builder::new()
                .name("mochi-wavein-recording".into())
                .spawn(move || {
                    let result = record_pcm(stop_worker, cancel_worker);
                    let _ = tx.send(result);
                })
                .map_err(|error| {
                    mochi_i18n::message(
                        "app.ai.voice.recorder.thread_start_failed",
                        &[("error", error.to_string())],
                    )
                })?;
            Ok(Self {
                stop,
                cancel,
                rx,
                join: Some(join),
            })
        }
        #[cfg(not(windows))]
        {
            Err(mochi_i18n::text("app.ai.voice.recorder.platform_unsupported").into())
        }
    }

    fn stop(&self) {
        self.stop.set();
    }

    fn cancel(&self) {
        self.cancel.set();
    }

    fn try_take_result(&mut self) -> Option<std::result::Result<Option<Vec<i16>>, String>> {
        match self.rx.try_recv() {
            Ok(result) => {
                if let Some(join) = self.join.take() {
                    let _ = join.join();
                }
                Some(result)
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                if let Some(join) = self.join.take() {
                    let _ = join.join();
                }
                Some(Err(mochi_i18n::text(
                    "app.ai.voice.status.recording_worker_stopped",
                )
                .into()))
            }
            Err(mpsc::TryRecvError::Empty) => None,
        }
    }
}

impl Drop for RecorderTask {
    fn drop(&mut self) {
        self.cancel.set();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(windows)]
struct EventHandle(usize);

#[cfg(windows)]
// SAFETY: Win32 事件内核对象句柄是进程内跨线程安全的，生命周期由 `Arc<EventHandle>` 统一管理。
unsafe impl Send for EventHandle {}
#[cfg(windows)]
// SAFETY: 对有效 Win32 事件句柄并发调用 `SetEvent` 与等待 API 在内核层是线程安全的。
unsafe impl Sync for EventHandle {}

#[cfg(windows)]
impl EventHandle {
    fn create(manual_reset: bool) -> windows::core::Result<Self> {
        use windows::{core::PCWSTR, Win32::System::Threading::CreateEventW};
        // SAFETY: 创建匿名未命名 Win32 事件对象，无外部指针别名约束。
        unsafe {
            CreateEventW(None, manual_reset, false, PCWSTR::null())
                .map(|handle| Self(handle.0 as usize))
        }
    }

    fn handle(&self) -> windows::Win32::Foundation::HANDLE {
        windows::Win32::Foundation::HANDLE(self.0 as *mut _)
    }

    fn set(&self) {
        // SAFETY: `self.handle()` 在 `EventHandle::drop` 之前始终持有有效事件句柄。
        let _ = unsafe { windows::Win32::System::Threading::SetEvent(self.handle()) };
    }
}

#[cfg(windows)]
impl Drop for EventHandle {
    fn drop(&mut self) {
        // SAFETY: 每个 `EventHandle` 独占其内核事件句柄，仅在析构时关闭一次。
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.handle()) };
    }
}

#[cfg(windows)]
struct WaveBuffer {
    bytes: Vec<u8>,
    header: windows::Win32::Media::Audio::WAVEHDR,
}

#[cfg(windows)]
struct WaveInDevice {
    handle: windows::Win32::Media::Audio::HWAVEIN,
    buffers: Vec<WaveBuffer>,
}

#[cfg(windows)]
impl WaveInDevice {
    fn collect_completed(&mut self, samples: &mut Vec<i16>, requeue: bool) {
        use windows::Win32::Media::Audio::{waveInAddBuffer, WHDR_DONE};
        for buffer in &mut self.buffers {
            if buffer.header.dwFlags & WHDR_DONE == 0 {
                continue;
            }
            let used = (buffer.header.dwBytesRecorded as usize).min(buffer.bytes.len());
            samples.extend(
                buffer.bytes[..used]
                    .chunks_exact(2)
                    .map(|chunk| i16::from_le_bytes([chunk[0], chunk[1]])),
            );
            if requeue {
                buffer.header.dwBytesRecorded = 0;
                // SAFETY: `self.handle` 与已 prepare 的 `buffer.header` 及其底层 `bytes` 在 `WaveInDevice` 存活期内保持有效且地址稳定。
                let _ = unsafe {
                    waveInAddBuffer(
                        self.handle,
                        &mut buffer.header,
                        std::mem::size_of::<windows::Win32::Media::Audio::WAVEHDR>() as u32,
                    )
                };
            }
        }
    }
}

#[cfg(windows)]
impl Drop for WaveInDevice {
    fn drop(&mut self) {
        use windows::Win32::Media::Audio::{
            waveInClose, waveInReset, waveInStop, waveInUnprepareHeader,
        };
        // SAFETY: 先停止并重置录音设备使驱动归还所有缓冲区，再逐个解除准备并关闭设备句柄，早于 `self.buffers` 释放。
        unsafe {
            let _ = waveInStop(self.handle);
            let _ = waveInReset(self.handle);
            for buffer in &mut self.buffers {
                let _ = waveInUnprepareHeader(
                    self.handle,
                    &mut buffer.header,
                    std::mem::size_of::<windows::Win32::Media::Audio::WAVEHDR>() as u32,
                );
            }
            let _ = waveInClose(self.handle);
        }
    }
}

#[cfg(windows)]
fn record_pcm(
    stop: Arc<EventHandle>,
    cancel: Arc<EventHandle>,
) -> std::result::Result<Option<Vec<i16>>, String> {
    use windows::{
        core::PSTR,
        Win32::{
            Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
            Media::Audio::{
                waveInAddBuffer, waveInOpen, waveInPrepareHeader, waveInReset, waveInStart,
                waveInStop, CALLBACK_EVENT, WAVEFORMATEX, WAVE_FORMAT_PCM, WAVE_MAPPER,
            },
            System::Threading::WaitForMultipleObjects,
        },
    };
    let audio_event = Arc::new(EventHandle::create(false).map_err(|error| error.to_string())?);
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: mochi_core::ai::voice::SAMPLE_RATE,
        nAvgBytesPerSec: mochi_core::ai::voice::SAMPLE_RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    // SAFETY: `HWAVEIN` 是透明指针包装，全零位模式可安全作为 `waveInOpen` 的输出参数初值。
    let mut handle = unsafe { std::mem::zeroed() };
    // SAFETY: `format` 与 `audio_event` 在本次调用及后续设备生命周期内均保持有效。
    let opened = unsafe {
        waveInOpen(
            Some(&mut handle),
            WAVE_MAPPER,
            &format,
            Some(audio_event.0),
            None,
            CALLBACK_EVENT,
        )
    };
    if opened != 0 {
        return Err(wave_error(opened));
    }
    let mut device = WaveInDevice {
        handle,
        buffers: Vec::with_capacity(4),
    };
    const BUFFER_BYTES: usize = 6_400;
    for _ in 0..4 {
        let mut bytes = vec![0u8; BUFFER_BYTES];
        let header = windows::Win32::Media::Audio::WAVEHDR {
            lpData: PSTR(bytes.as_mut_ptr().cast()),
            dwBufferLength: bytes.len() as u32,
            ..Default::default()
        };
        device.buffers.push(WaveBuffer { bytes, header });
    }
    for buffer in &mut device.buffers {
        // SAFETY: `buffer.bytes` 为固定容量的堆分配切片，在 `WaveInDevice::drop` 解除准备前不会重新分配。
        let prepared = unsafe {
            waveInPrepareHeader(
                device.handle,
                &mut buffer.header,
                std::mem::size_of::<windows::Win32::Media::Audio::WAVEHDR>() as u32,
            )
        };
        if prepared != 0 {
            return Err(wave_error(prepared));
        }
        // SAFETY: `buffer.header` 已通过 `waveInPrepareHeader` 校验，且由 `device` 持有至录音结束。
        let queued = unsafe {
            waveInAddBuffer(
                device.handle,
                &mut buffer.header,
                std::mem::size_of::<windows::Win32::Media::Audio::WAVEHDR>() as u32,
            )
        };
        if queued != 0 {
            return Err(wave_error(queued));
        }
    }
    // SAFETY: `device.handle` 已成功打开且缓冲区均已入队。
    let started = unsafe { waveInStart(device.handle) };
    if started != 0 {
        return Err(wave_error(started));
    }
    let handles = [audio_event.handle(), stop.handle(), cancel.handle()];
    let started_at = std::time::Instant::now();
    let max_duration = std::time::Duration::from_secs(u64::from(MAX_RECORDING_SECONDS));
    let mut samples = Vec::with_capacity(
        mochi_core::ai::voice::SAMPLE_RATE as usize * MAX_RECORDING_SECONDS as usize,
    );
    loop {
        let elapsed = started_at.elapsed();
        if elapsed >= max_duration {
            break;
        }
        let remaining = max_duration - elapsed;
        let timeout_ms = remaining.as_millis().clamp(1, 1_000) as u32;
        // SAFETY: `handles` 中的三个事件句柄均由各自的 `Arc<EventHandle>` 在整段循环期间保持存活。
        let wait = unsafe { WaitForMultipleObjects(&handles, false, timeout_ms) };
        match wait.0 {
            value if value == WAIT_OBJECT_0.0 => device.collect_completed(&mut samples, true),
            value if value == WAIT_OBJECT_0.0 + 1 => break,
            value if value == WAIT_OBJECT_0.0 + 2 => return Ok(None),
            value if value == WAIT_TIMEOUT.0 => continue,
            _ => return Err(mochi_i18n::text("app.ai.voice.recorder.wait_failed").into()),
        }
    }
    // SAFETY: 停止并重置已打开的录音设备，使驱动归还全部已入队缓冲区。
    unsafe {
        let _ = waveInStop(device.handle);
        let _ = waveInReset(device.handle);
    }
    device.collect_completed(&mut samples, false);
    // 只有 cancel event 被信号化才返回 None；普通停止和 2 分钟上限保留样本。
    // SAFETY: `cancel` 由 `Arc<EventHandle>` 持有，0 超时轮询不会阻塞或悬垂。
    let cancel_signaled = unsafe { WaitForMultipleObjects(&[cancel.handle()], false, 0) };
    if cancel_signaled.0 == WAIT_OBJECT_0.0 {
        return Ok(None);
    }
    Ok(Some(samples))
}

#[cfg(not(windows))]
struct EventHandle;

#[cfg(not(windows))]
impl EventHandle {
    fn set(&self) {}
}

#[cfg(windows)]
fn wave_error(code: u32) -> String {
    use windows::Win32::Media::Audio::waveInGetErrorTextW;
    let mut text = [0u16; 256];
    // SAFETY: `text` 为栈上可写 UTF-16 数组，`windows` 绑定按切片长度传入缓冲区上限。
    let result = unsafe { waveInGetErrorTextW(code, &mut text) };
    if result == 0 {
        let end = text
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(text.len());
        let description = String::from_utf16_lossy(&text[..end]);
        if !description.is_empty() {
            return mochi_i18n::message(
                "app.ai.voice.recorder.capture_failed",
                &[("description", description)],
            );
        }
    }
    mochi_i18n::message(
        "app.ai.voice.recorder.wave_error",
        &[("code", code.to_string())],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_voice_attempt_replaces_stale_chat_error_with_actionable_status() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.ai.panel.error = "上一次聊天连接失败".into();
        app.toggle_voice_from_command();
        assert!(app.ai.panel.error.is_empty());
        assert!(app.ai.panel.voice_status.contains("启用语音输入"));
        assert!(app.ai.voice.capture.is_none());
    }

    #[test]
    fn voice_button_keeps_keyboard_focus_in_composer() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.focus = Focus::Main;
        app.ai.panel.voice_enabled = true;
        app.ai.panel.voice_busy = true; // Avoid a live microphone; only test the button's focus.
        app.ai.layout = assistant::layout(&app.ai.panel, Rect::from_size(0.0, 0.0, 480.0, 640.0));
        let rect = app.ai.layout.rect_of(assistant::Hit::VoiceInput).unwrap();
        app.on_assistant_click(
            HWND::default(),
            (rect.left + rect.right) / 2.0,
            (rect.top + rect.bottom) / 2.0,
        );
        assert_eq!(app.focus, Focus::AiInput);
        assert!(app.ai.voice.capture.is_none());
    }

    #[test]
    fn other_providers_keep_the_configured_voice_backend() {
        let fixture = crate::test_support::SettingsFixture::new();
        let app = App::with_settings(fixture.service()).unwrap();
        let provider = mochi_core::ai::models::AiProvider {
            id: "voice-api".into(),
            name: "API".into(),
            protocol: "openai-completions".into(),
            base_url: "https://example.test/v1".into(),
            model: "test-model".into(),
            ..Default::default()
        };
        mochi_core::ai::providers::save(&app.settings, provider.clone()).unwrap();
        mochi_core::ai::providers::select(&app.settings, &provider.id).unwrap();
        for (key, value) in [
            ("ai.voice.provider", "cloud"),
            ("ai.voice.url", "https://speech.example.test/v1"),
            ("ai.voice.model", "test-asr"),
            ("ai.voice.api_key", "test-key"),
        ] {
            app.app_settings.write(
                app_settings::descriptor(key).unwrap(),
                &app_settings::SettingValue::Text(value.into()),
            );
        }
        assert!(matches!(
            app.voice_backend().unwrap(),
            TranscriptionBackend::Cloud { .. }
        ));
    }

    #[test]
    fn transcription_appends_to_shared_composer_without_sending_or_replacing_draft() {
        let mut composer = TextField::new("输入消息").with_text("请帮我整理：");
        append_transcription(&mut composer, "今天的讨论结论");
        assert_eq!(composer.text(), "请帮我整理：\n今天的讨论结论");
        let mut empty = TextField::new("输入消息");
        append_transcription(&mut empty, "新语音内容");
        assert_eq!(empty.text(), "新语音内容");
    }

    #[test]
    fn transcription_waits_for_ime_commit_and_keeps_the_result_queued() {
        let mut input = TextField::new("输入消息").with_text("draft");
        input.buffer.set_composition("pinyin", 6);
        let mut pending = VecDeque::from(["转写文字".to_owned()]);
        assert_eq!(drain_pending_transcriptions(&mut pending, &mut input), 0);
        assert_eq!(pending.len(), 1);
        input.buffer.commit_composition("拼音");
        assert_eq!(drain_pending_transcriptions(&mut pending, &mut input), 1);
        assert!(pending.is_empty());
        assert_eq!(input.text(), "draft拼音\n转写文字");
    }

    #[test]
    fn background_transcription_updates_only_its_surface_without_changing_focus() {
        use super::super::ai_surfaces::Surface;
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        app.ai_focus_surface(Surface::Page);
        app.ai.panel.input.set_text("page draft");
        app.focus = Focus::Main;
        app.ai_activate_surface(Surface::Companion);
        app.ai
            .voice
            .pending_text
            .push_back("companion transcription".into());
        app.poll_voice_input();
        assert_eq!(app.ai.panel.input.text(), "companion transcription");
        assert_eq!(app.focus, Focus::Main);
        app.ai_activate_surface(Surface::Page);
        assert_eq!(app.ai.panel.input.text(), "page draft");
        assert_eq!(app.ai_surfaces.focused, Surface::Page);
    }
}

#[cfg(test)]
#[path = "ai_voice/send_tests.rs"]
mod send_tests;
