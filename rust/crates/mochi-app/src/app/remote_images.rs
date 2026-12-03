//! 文档网络图片只为当前可见区域加载，最多 4 个并发请求；离开视口后由渲染器有界缓存保留。
use super::*;

const MAX_CONCURRENT_DOWNLOADS: usize = 4;

fn visible_urls(list: &crate::ui::draw::DrawList, viewport: Rect) -> HashSet<String> {
    list.visible_resources(viewport)
        .into_iter()
        .filter_map(|index| match &list.cmds()[index] {
            crate::ui::draw::DrawCmd::Image { src, .. }
                if src.starts_with("https://") || src.starts_with("http://") =>
            {
                Some(src.clone())
            }
            _ => None,
        })
        .collect()
}

#[derive(Default)]
pub(super) struct State {
    visible: HashMap<String, u64>,
    pending: HashMap<String, u64>,
    failed: HashSet<String>,
    next_generation: u64,
}

impl State {
    fn update_visible(&mut self, visible: HashSet<String>) {
        self.visible.retain(|url, _| visible.contains(url));
        self.failed.retain(|url| visible.contains(url));
        for url in visible {
            if !self.visible.contains_key(&url) {
                self.next_generation = self.next_generation.wrapping_add(1);
                self.visible.insert(url, self.next_generation);
            }
        }
    }

    fn requests(&mut self, mut cached: impl FnMut(&str) -> bool) -> Vec<(String, u64)> {
        let mut requests = Vec::new();
        for (url, generation) in &self.visible {
            // Touch every visible resource even when all download slots are occupied.
            if cached(url)
                || self.failed.contains(url)
                || self.pending.contains_key(url)
                || self.pending.len() >= MAX_CONCURRENT_DOWNLOADS
            {
                continue;
            }
            self.pending.insert(url.clone(), *generation);
            requests.push((url.clone(), *generation));
        }
        requests
    }

    fn finish_request(&mut self, url: &str, generation: u64) -> bool {
        if self.pending.get(url) != Some(&generation) {
            return false;
        }
        self.pending.remove(url);
        self.visible.get(url) == Some(&generation)
    }

    fn disable(&mut self) {
        self.visible.clear();
        self.failed.clear();
        // The worker still occupies a slot until its completion is consumed.
    }
}

impl App {
    pub(super) fn disable_remote_images(&mut self) {
        self.remote_images.disable();
        crate::app::remote_image_cache::global().clear();
        self.renderer.forget_remote_images();
    }

    pub(super) fn sync_remote_images(&mut self) {
        let allowed = crate::ui::settings_values::boolean("security.loadRemoteImages", true);
        if !allowed {
            self.disable_remote_images();
            return;
        }
        self.remote_images
            .update_visible(visible_urls(&self.list, self.renderer.viewport()));
        for (url, generation) in self
            .remote_images
            .requests(|url| self.renderer.has_cached_image(url))
        {
            self.file_jobs
                .submit(PathBuf::new(), self.hwnd_raw, move || {
                    let result = mochi_core::link_files::fetch_image(&url)
                        .and_then(|bytes| {
                            let (w, h) = crate::ui::imginfo::dimensions_from_bytes(&bytes)
                                .ok_or_else(|| anyhow::anyhow!("无法识别图片格式"))?;
                            if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 32_000_000 {
                                anyhow::bail!("图片尺寸超过限制")
                            }
                            Ok((bytes, (w, h)))
                        })
                        .map_err(|e| e.to_string());
                    Ok(crate::file_runtime::Payload::Image {
                        url,
                        generation,
                        result,
                    })
                });
        }
    }
    pub(super) fn finish_remote_image(
        &mut self,
        url: String,
        generation: u64,
        result: std::result::Result<(Vec<u8>, (u32, u32)), String>,
    ) {
        if !crate::ui::settings_values::boolean("security.loadRemoteImages", true) {
            self.disable_remote_images();
        }
        if !self.remote_images.finish_request(&url, generation) {
            return;
        }
        match result {
            Ok((bytes, size)) => {
                crate::app::remote_image_cache::global().insert(url.clone(), bytes.clone(), size);
                self.renderer.register_bytes(&url, bytes);
                self.doc.set_image_size(&url, size);
                crate::ui::ai_markdown::set_image_size(&url, size);
                let focused = self.split.layout.focused_pane;
                for (pane_id, pane) in &mut self.split.panes {
                    if *pane_id != focused {
                        pane.doc.set_image_size(&url, size);
                    }
                }
            }
            Err(_) => {
                crate::app::remote_image_cache::global().mark_failed(&url);
                self.remote_images.failed.insert(url);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGE: &str = "https://example.com/image.png";

    fn visible(urls: &[&str]) -> HashSet<String> {
        urls.iter().map(|url| (*url).to_owned()).collect()
    }

    #[test]
    fn downloads_only_include_visible_http_images_with_nested_clips() {
        let mut list = crate::ui::draw::DrawList::new();
        let viewport = Rect::from_size(0.0, 0.0, 100.0, 100.0);
        list.image(Rect::from_size(99.0, 20.0, 30.0, 20.0), IMAGE, "");
        list.image(viewport, "mem://pdf/page", "");
        list.image(viewport, "C:/image.png", "");
        list.image(
            Rect::from_size(100.0, 20.0, 30.0, 20.0),
            "https://example.com/outside.png",
            "",
        );
        list.push_clip(Rect::from_size(0.0, 0.0, 50.0, 50.0));
        list.push_clip(Rect::from_size(70.0, 0.0, 30.0, 30.0));
        list.image(viewport, "https://example.com/clipped.png", "");
        list.pop_clip();
        list.pop_clip();
        list.image_thumbnail(
            Rect::from_size(10.0, 10.0, 20.0, 20.0),
            "http://example.com/thumbnail.png",
            "",
        );
        list.image_rotated(
            Rect::from_size(120.0, 0.0, 20.0, 100.0),
            "https://example.com/rotated.png",
            "",
            90,
        );
        assert_eq!(
            visible_urls(&list, viewport),
            visible(&[
                IMAGE,
                "http://example.com/thumbnail.png",
                "https://example.com/rotated.png",
            ])
        );
    }

    #[test]
    fn cached_images_do_not_download_again_after_viewport_boundary_changes() {
        let mut state = State::default();
        state.update_visible(visible(&[IMAGE]));
        let (url, generation) = state.requests(|_| false).pop().unwrap();
        assert!(state.finish_request(&url, generation));

        let cached = HashSet::from([url]);
        for _ in 0..8 {
            state.update_visible(HashSet::new());
            assert!(state.requests(|url| cached.contains(url)).is_empty());
            state.update_visible(visible(&[IMAGE]));
            assert!(state.requests(|url| cached.contains(url)).is_empty());
        }
    }

    #[test]
    fn leaving_and_reentering_rejects_the_previous_download_generation() {
        let mut state = State::default();
        state.update_visible(visible(&[IMAGE]));
        let (url, old_generation) = state.requests(|_| false).pop().unwrap();
        state.update_visible(HashSet::new());
        state.update_visible(visible(&[IMAGE]));
        assert!(state.requests(|_| false).is_empty());
        assert!(!state.finish_request(&url, old_generation));

        let (_, generation) = state.requests(|_| false).pop().unwrap();
        assert_ne!(generation, old_generation);
        assert!(!state.finish_request(&url, old_generation));
        assert_eq!(state.pending.get(&url), Some(&generation));
        assert!(state.finish_request(&url, generation));
    }

    #[test]
    fn disabling_then_reenabling_rejects_in_flight_results() {
        let mut state = State::default();
        state.update_visible(visible(&[IMAGE]));
        let (url, old_generation) = state.requests(|_| false).pop().unwrap();
        state.failed.insert("https://example.com/failed.png".into());
        state.disable();
        assert!(state.visible.is_empty());
        assert!(state.failed.is_empty());
        assert_eq!(state.pending.len(), 1);

        state.update_visible(visible(&[IMAGE]));
        assert!(!state.finish_request(&url, old_generation));
        let (_, generation) = state.requests(|_| false).pop().unwrap();
        assert_ne!(generation, old_generation);
        assert!(state.finish_request(&url, generation));
    }

    #[test]
    fn obsolete_downloads_keep_their_concurrency_slots_until_completion() {
        let mut state = State::default();
        state.update_visible(visible(&[
            "https://example.com/1.png",
            "https://example.com/2.png",
            "https://example.com/3.png",
            "https://example.com/4.png",
            "https://example.com/5.png",
        ]));
        let requests = state.requests(|_| false);
        assert_eq!(requests.len(), MAX_CONCURRENT_DOWNLOADS);
        state.disable();
        state.update_visible(visible(&[IMAGE]));
        let mut touched = Vec::new();
        assert!(state
            .requests(|url| {
                touched.push(url.to_owned());
                false
            })
            .is_empty());
        assert_eq!(touched, [IMAGE]);
        assert_eq!(state.pending.len(), MAX_CONCURRENT_DOWNLOADS);

        let (old_url, generation) = &requests[0];
        assert!(!state.finish_request(old_url, *generation));
        assert_eq!(state.requests(|_| false).len(), 1);
        assert_eq!(state.pending.len(), MAX_CONCURRENT_DOWNLOADS);
    }

    #[test]
    fn failed_downloads_retry_only_after_a_new_visible_period() {
        let mut state = State::default();
        state.update_visible(visible(&[IMAGE]));
        let (url, generation) = state.requests(|_| false).pop().unwrap();
        assert!(state.finish_request(&url, generation));
        state.failed.insert(url);
        state.update_visible(visible(&[IMAGE]));
        assert!(state.requests(|_| false).is_empty());
        state.update_visible(HashSet::new());
        state.update_visible(visible(&[IMAGE]));
        assert_eq!(state.requests(|_| false).len(), 1);
    }

    #[test]
    fn disabling_setting_immediately_clears_remote_cache_and_rejects_late_results() {
        let previous_settings = crate::ui::settings_values::snapshot();
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root = tempfile::tempdir().unwrap();
        let settings = Arc::new(SettingsService::new(Some(
            root.path().join("settings.json"),
        )));
        let mut app = App::with_settings(settings).unwrap();
        let lagging = "https://example.com/offscreen.png";
        app.renderer.register_bytes(IMAGE, vec![1]);
        app.renderer.register_bytes(lagging, vec![2]);
        app.renderer.register_bytes("mem://pdf/page", vec![3]);
        app.remote_images.update_visible(visible(&[IMAGE]));
        let (_, generation) = app.remote_images.requests(|_| false).pop().unwrap();

        let descriptor = app_settings::descriptor("security.loadRemoteImages").unwrap();
        app.app_settings
            .write(descriptor, &SettingValue::Bool(false));
        app.apply_setting_side_effects("security.loadRemoteImages");
        assert!(!app.renderer.has_cached_image(IMAGE));
        assert!(!app.renderer.has_cached_image(lagging));
        assert!(app.renderer.has_bytes("mem://pdf/page"));
        assert!(app.remote_images.visible.is_empty());

        app.finish_remote_image(IMAGE.into(), generation, Ok((vec![4], (1, 1))));
        assert!(!app.renderer.has_cached_image(IMAGE));
        assert!(app.remote_images.pending.is_empty());
        crate::ui::settings_values::restore(previous_settings);
    }
}
