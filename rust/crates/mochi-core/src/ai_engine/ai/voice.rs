//! 手动语音转写：OpenAI 兼容服务与本机 whisper.cpp CLI。
use anyhow::{bail, ensure, Context, Result};
use sha1::{Digest, Sha1};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub const SAMPLE_RATE: u32 = 16_000;
pub const MAX_RECORDING_SECONDS: u32 = 120;
const MAX_WAV_BYTES: usize = 44 + SAMPLE_RATE as usize * 2 * MAX_RECORDING_SECONDS as usize;
const MAX_RESPONSE_BYTES: u64 = 64 * 1024;
const LOCAL_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone)]
pub enum TranscriptionBackend {
    Cloud {
        url: String,
        model: String,
        api_key: String,
    },
    Local {
        executable: PathBuf,
        model: PathBuf,
    },
}

/// 把 16kHz、单声道、PCM 16-bit 样本封装为标准 RIFF/WAVE。
pub fn encode_wav(samples: &[i16]) -> Result<Vec<u8>> {
    ensure!(
        samples.len() <= SAMPLE_RATE as usize * MAX_RECORDING_SECONDS as usize,
        "{}",
        mochi_i18n::text("core.ai.voice.recording_too_long")
    );
    let data_len = samples
        .len()
        .checked_mul(2)
        .context(mochi_i18n::text("core.ai.voice.recording_length_overflow"))?;
    let riff_len = 36usize
        .checked_add(data_len)
        .context(mochi_i18n::text("core.ai.voice.wav_length_overflow"))?;
    ensure!(
        riff_len <= u32::MAX as usize,
        "{}",
        mochi_i18n::text("core.ai.voice.wav_too_large")
    );
    let mut wav = Vec::with_capacity(44 + data_len);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(riff_len as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(data_len as u32).to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    Ok(wav)
}

pub fn transcribe(wav: &[u8], backend: &TranscriptionBackend) -> Result<String> {
    validate_wav(wav)?;
    match backend {
        TranscriptionBackend::Cloud {
            url,
            model,
            api_key,
        } => transcribe_cloud(wav, url, model, api_key),
        TranscriptionBackend::Local { executable, model } => {
            transcribe_local(wav, executable, model)
        }
    }
}

pub(super) fn validate_wav(wav: &[u8]) -> Result<()> {
    ensure!(
        wav.len() >= 44 && wav.len() <= MAX_WAV_BYTES,
        "{}",
        mochi_i18n::text("core.ai.voice.wav_size_invalid")
    );
    ensure!(
        &wav[..4] == b"RIFF" && &wav[8..12] == b"WAVE",
        "{}",
        mochi_i18n::text("core.ai.voice.not_riff_wave")
    );
    ensure!(
        &wav[12..16] == b"fmt " && &wav[36..40] == b"data",
        "{}",
        mochi_i18n::text("core.ai.voice.pcm_header_invalid")
    );
    ensure!(
        u16::from_le_bytes([wav[20], wav[21]]) == 1,
        "{}",
        mochi_i18n::text("core.ai.voice.pcm_only")
    );
    ensure!(
        u16::from_le_bytes([wav[22], wav[23]]) == 1,
        "{}",
        mochi_i18n::text("core.ai.voice.mono_required")
    );
    ensure!(
        u32::from_le_bytes(wav[24..28].try_into().unwrap()) == SAMPLE_RATE
            && u16::from_le_bytes([wav[34], wav[35]]) == 16,
        "{}",
        mochi_i18n::text("core.ai.voice.format_required")
    );
    ensure!(
        u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize == wav.len() - 44,
        "{}",
        mochi_i18n::text("core.ai.voice.data_length_mismatch")
    );
    Ok(())
}

pub fn transcription_url(endpoint: &str) -> Result<String> {
    let mut url =
        url::Url::parse(endpoint.trim()).context(mochi_i18n::text("core.ai.voice.url_invalid"))?;
    ensure!(
        matches!(url.scheme(), "https" | "http"),
        "{}",
        mochi_i18n::text("core.ai.voice.http_scheme_required")
    );
    let path = url.path().trim_end_matches('/');
    if !path.ends_with("/audio/transcriptions") {
        url.set_path(&format!("{path}/audio/transcriptions"));
    }
    Ok(url.into())
}

fn multipart_body(model: &str, wav: &[u8], boundary: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav.len() + model.len() + 512);
    let mut field = |name: &str, value: &str| {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    };
    field("model", model);
    field("response_format", "json");
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"recording.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(wav);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

fn transcribe_cloud(wav: &[u8], endpoint: &str, model: &str, api_key: &str) -> Result<String> {
    ensure!(
        !model.trim().is_empty(),
        "{}",
        mochi_i18n::text("core.ai.voice.model_required")
    );
    ensure!(
        !api_key.trim().is_empty(),
        "{}",
        mochi_i18n::text("core.ai.voice.api_key_required")
    );
    let url = transcription_url(endpoint)?;
    let boundary = format!("InkcoveVoice{}", crate::paths::random_base36(24));
    let body = multipart_body(model.trim(), wav, &boundary);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .timeout_connect(Some(Duration::from_secs(12)))
        .timeout_global(Some(Duration::from_secs(180)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .post(&url)
        .header("Authorization", &format!("Bearer {}", api_key.trim()))
        .header(
            "Content-Type",
            &format!("multipart/form-data; boundary={boundary}"),
        )
        .send(&body)
        .context(mochi_i18n::text("core.ai.voice.service_connect_failed"))?;
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        let mut detail = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(MAX_RESPONSE_BYTES)
            .read_to_end(&mut detail)
            .context(mochi_i18n::text("core.ai.voice.error_response_read_failed"))?;
        bail!(
            "{}",
            mochi_i18n::message(
                "core.ai.voice.service_http_error",
                &[
                    ("status", status.to_string()),
                    (
                        "details",
                        String::from_utf8_lossy(&detail).trim().to_owned()
                    )
                ],
            )
        );
    }
    let value: serde_json::Value = response
        .body_mut()
        .read_json()
        .context(mochi_i18n::text("core.ai.voice.response_invalid_json"))?;
    let text = value["text"].as_str().unwrap_or_default().trim();
    ensure!(
        !text.is_empty(),
        "{}",
        mochi_i18n::text("core.ai.voice.result_empty")
    );
    Ok(text.to_owned())
}

fn temp_path(extension: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "mochi-voice-{}.{}",
        crate::paths::random_base36(18),
        extension
    ))
}

fn transcribe_local(wav: &[u8], executable: &Path, model: &Path) -> Result<String> {
    ensure!(
        model.is_file(),
        "{}",
        mochi_i18n::text("core.ai.voice.local_model_missing")
    );
    let input = temp_path("wav");
    let output_base = temp_path("transcript");
    let output = output_base.with_extension("txt");
    let _cleanup = TempVoiceFiles(vec![input.clone(), output.clone()]);
    fs::write(&input, wav).context(mochi_i18n::text("core.ai.voice.temp_wav_write_failed"))?;

    // Command::args 传独立参数，不经过 shell；隐藏 Windows 子进程窗口。
    let mut command = Command::new(executable);
    command
        .arg("-m")
        .arg(model)
        .arg("-f")
        .arg(&input)
        .arg("-otxt")
        .arg("-of")
        .arg(&output_base)
        .arg("-nt")
        .arg("-np")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use mochi_platform::process::HiddenCommandExt;
        command.hide_window();
    }
    let mut child = command
        .spawn()
        .context(mochi_i18n::text("core.ai.voice.cli_start_failed"))?;
    let deadline = Instant::now() + LOCAL_TIMEOUT;
    let status = loop {
        if let Some(status) = child
            .try_wait()
            .context(mochi_i18n::text("core.ai.voice.cli_status_read_failed"))?
        {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!(
                "{}",
                mochi_i18n::text("core.ai.voice.transcription_timeout")
            );
        }
        std::thread::sleep(Duration::from_millis(80));
    };
    ensure!(
        status.success(),
        "{}",
        mochi_i18n::message(
            "core.ai.voice.cli_transcription_failed",
            &[("status", status.to_string())]
        )
    );
    let text = fs::read_to_string(&output)
        .context(mochi_i18n::text("core.ai.voice.transcript_missing"))?;
    ensure!(
        !text.trim().is_empty(),
        "{}",
        mochi_i18n::text("core.ai.voice.result_empty")
    );
    Ok(text.trim().to_owned())
}

struct TempVoiceFiles(Vec<PathBuf>);

impl Drop for TempVoiceFiles {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

#[derive(Clone, Copy)]
struct ModelInfo {
    id: &'static str,
    sha1: &'static str,
    max_bytes: u64,
}

const MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "tiny",
        sha1: "bd577a113a864445d4c299885e0cb97d4ba92b5f",
        max_bytes: 90 * 1024 * 1024,
    },
    ModelInfo {
        id: "base",
        sha1: "465707469ff3a37a2b9b8d8f89f2f99de7299dac",
        max_bytes: 160 * 1024 * 1024,
    },
    ModelInfo {
        id: "small",
        sha1: "55356645c2b361a969dfd0ef2c5a50d530afd8d5",
        max_bytes: 520 * 1024 * 1024,
    },
    ModelInfo {
        id: "medium",
        sha1: "fd9727b6e1217c2f614f9b698455c4ffd82463b4",
        max_bytes: 1700 * 1024 * 1024,
    },
    ModelInfo {
        id: "large-v3-turbo",
        sha1: "4af2b29d7ec73d781377bfd1758ca957a807e941",
        max_bytes: 1700 * 1024 * 1024,
    },
];

pub fn model_cache_path(cache_dir: &Path, model_id: &str) -> Result<PathBuf> {
    let info = MODELS
        .iter()
        .find(|model| model.id == model_id)
        .context(mochi_i18n::text("core.ai.voice.model_unsupported"))?;
    Ok(cache_dir.join(format!("ggml-{}.bin", info.id)))
}

pub fn model_download_url(model_id: &str) -> Result<String> {
    let _ = model_cache_path(Path::new("."), model_id)?;
    Ok(format!(
        "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-{model_id}.bin?download=true"
    ))
}

/// 只由显式下载按钮调用。先写临时文件，再按官方模型清单 SHA-1 校验后原子替换。
pub fn download_model(cache_dir: &Path, model_id: &str) -> Result<PathBuf> {
    let info = MODELS
        .iter()
        .find(|model| model.id == model_id)
        .context(mochi_i18n::text("core.ai.voice.model_unsupported"))?;
    fs::create_dir_all(cache_dir).context(mochi_i18n::text("core.ai.voice.cache_create_failed"))?;
    let target = model_cache_path(cache_dir, model_id)?;
    if target.is_file() && verify_model(&target, *info).unwrap_or(false) {
        return Ok(target);
    }
    let url = model_download_url(model_id)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(7200)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent
        .get(&url)
        .header("User-Agent", "Inkcove/1.5")
        .call()
        .context(mochi_i18n::text(
            "core.ai.voice.model_repository_connect_failed",
        ))?;
    ensure!(
        (200..300).contains(&response.status().as_u16()),
        "{}",
        mochi_i18n::message(
            "core.ai.voice.model_repository_http_error",
            &[("status", response.status().as_u16().to_string())]
        ),
    );
    let mut staged = crate::fs_atomic::StagedFile::new(&target)
        .context(mochi_i18n::text("core.ai.voice.model_temp_create_failed"))?;
    let copied = {
        let mut reader = response.body_mut().as_reader().take(info.max_bytes + 1);
        std::io::copy(&mut reader, staged.file_mut())
            .context(mochi_i18n::text("core.ai.voice.model_download_interrupted"))?
    };
    ensure!(
        copied > 10 * 1024 * 1024 && copied <= info.max_bytes,
        "{}",
        mochi_i18n::text("core.ai.voice.model_size_invalid")
    );
    staged
        .file_mut()
        .sync_all()
        .context(mochi_i18n::text("core.ai.voice.model_sync_failed"))?;
    ensure!(
        verify_model(staged.path(), *info)?,
        "{}",
        mochi_i18n::text("core.ai.voice.model_checksum_failed")
    );
    staged
        .commit(&target)
        .context(mochi_i18n::text("core.ai.voice.model_install_failed"))?;
    Ok(target)
}

fn verify_model(path: &Path, info: ModelInfo) -> Result<bool> {
    let mut input = File::open(path)?;
    let mut hash = Sha1::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total = total.saturating_add(count as u64);
        if total > info.max_bytes {
            return Ok(false);
        }
        hash.update(&buffer[..count]);
    }
    let digest = hash.finalize();
    let hex = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok(hex == info.sha1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_writer_emits_mono_16khz_pcm_and_exact_sizes() {
        let wav = encode_wav(&[0, 1, -1, i16::MIN]).unwrap();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()), 44);
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 1);
        assert_eq!(u32::from_le_bytes(wav[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u16::from_le_bytes([wav[34], wav[35]]), 16);
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 8);
        validate_wav(&wav).unwrap();
        assert!(encode_wav(&vec![0; 16_000 * 121]).is_err());
    }

    #[test]
    fn cloud_request_posts_openai_multipart_with_wav_and_parses_text() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            thread,
        };
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut header_end = None;
            let mut content_length = 0usize;
            loop {
                let count = stream.read(&mut chunk).unwrap();
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..count]);
                if header_end.is_none() {
                    if let Some(index) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(index + 4);
                        let headers = String::from_utf8_lossy(&request[..index]);
                        content_length = headers
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                    }
                }
                if header_end.is_some_and(|start| request.len() >= start + content_length) {
                    break;
                }
            }
            let request_text = String::from_utf8_lossy(&request);
            assert!(request_text.starts_with("POST /v1/audio/transcriptions HTTP/1.1"));
            assert!(request_text.lines().any(|line| {
                line.split_once(':').is_some_and(|(name, value)| {
                    name.eq_ignore_ascii_case("authorization") && value.trim() == "Bearer test-key"
                })
            }));
            assert!(request_text.contains("name=\"model\""));
            assert!(request_text.contains("tiny-transcribe"));
            assert!(request.windows(4).any(|w| w == b"RIFF"));
            let body = br#"{"text":"recognized words"}"#;
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            stream.write_all(response.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        });
        let wav = encode_wav(&[0, 1, 2, 3]).unwrap();
        let text = transcribe_cloud(
            &wav,
            &format!("http://{address}/v1/"),
            "tiny-transcribe",
            "test-key",
        )
        .unwrap();
        server.join().unwrap();
        assert_eq!(text, "recognized words");
    }

    #[test]
    fn cloud_error_response_keeps_chinese_body_for_client_and_server_errors() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            thread,
        };

        for (status, reason) in [(422, "Unprocessable Entity"), (503, "Service Unavailable")] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let address = listener.local_addr().unwrap();
            let server = thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut header_end = None;
                let mut content_length = 0usize;
                loop {
                    let count = stream.read(&mut chunk).unwrap();
                    if count == 0 {
                        break;
                    }
                    request.extend_from_slice(&chunk[..count]);
                    if header_end.is_none() {
                        if let Some(index) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(index + 4);
                            let headers = String::from_utf8_lossy(&request[..index]);
                            content_length = headers
                                .lines()
                                .find_map(|line| {
                                    let (name, value) = line.split_once(':')?;
                                    name.eq_ignore_ascii_case("content-length")
                                        .then(|| value.trim().parse().ok())
                                        .flatten()
                                })
                                .unwrap_or(0);
                        }
                    }
                    if header_end.is_some_and(|start| request.len() >= start + content_length) {
                        break;
                    }
                }

                let body = r#"{"error":"录音无法识别，请检查语音服务配置"}"#;
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
                stream.write_all(body.as_bytes()).unwrap();
            });

            let wav = encode_wav(&[0, 1, 2, 3]).unwrap();
            let error = transcribe_cloud(
                &wav,
                &format!("http://{address}/v1"),
                "tiny-transcribe",
                "test-key",
            )
            .unwrap_err()
            .to_string();
            server.join().unwrap();

            assert!(error.contains(&format!("HTTP {status}")), "{error}");
            assert!(
                error.contains("录音无法识别，请检查语音服务配置"),
                "{error}"
            );
        }
    }

    #[test]
    fn model_download_is_restricted_to_official_named_ggml_models() {
        assert_eq!(
            model_download_url("base").unwrap(),
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin?download=true"
        );
        assert!(model_download_url("../../outside").is_err());
        assert!(model_cache_path(Path::new("cache"), "large-v3-turbo")
            .unwrap()
            .ends_with("ggml-large-v3-turbo.bin"));
    }
}
