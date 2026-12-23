//! 有界图标后台队列；提取不占用原生 UI 或文件操作的 Shell STA。
use super::IconRaw;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::{
    mpsc::{sync_channel, SyncSender},
    Arc,
};
use std::time::{Duration, Instant};

pub(super) const RAW_BYTE_LIMIT: usize = 32 * 1024 * 1024;
pub(super) const RAW_ENTRY_LIMIT: usize = 512;
const QUEUE_LIMIT: usize = 64;

pub(crate) struct IconRequest {
    pub id: String,
    pub version: String,
    pub size: u32,
    pub epoch: u64,
    pub submitted: Instant,
}

pub(crate) struct IconCompletion {
    pub request: IconRequest,
    pub result: Result<IconRaw, String>,
}

pub(super) struct IconPipeline {
    sender: SyncSender<IconRequest>,
}

impl IconPipeline {
    pub fn new() -> Self {
        let (sender, receiver) = sync_channel::<IconRequest>(QUEUE_LIMIT);
        let receiver = Arc::new(Mutex::new(receiver));
        for index in 0..2 {
            let receiver = receiver.clone();
            std::thread::Builder::new()
                .name(format!("saura-icons-{index}"))
                .spawn(move || {
                    unsafe {
                        let _ = windows::Win32::System::Ole::OleInitialize(None);
                    }
                    loop {
                        let request = match receiver.lock().recv() {
                            Ok(request) => request,
                            Err(_) => break,
                        };
                        let result = if request.submitted.elapsed() > Duration::from_secs(5) {
                            Err("icon request expired".into())
                        } else {
                            crate::shell::image_proxy::extract_raw_versioned(&request.id, request.size,&request.version)
                                .map(|(w, h, bgra)| IconRaw { w, h, bgra })
                        };
                        super::notify(super::NativeEvent::IconReady(IconCompletion {
                            request,
                            result,
                        }));
                    }
                    unsafe {
                        windows::Win32::System::Ole::OleUninitialize();
                    }
                })
                .expect("spawn icon worker");
        }
        Self { sender }
    }

    pub fn submit(&self, request: IconRequest) -> bool {
        self.sender.try_send(request).is_ok()
    }
}

/// raw 像素和 UI 记录共用淘汰策略；可视区优先但仍服从硬预算。
pub(super) fn trim_raw(
    icons: &mut HashMap<String, IconRaw>,
    touched: &mut HashMap<String, Instant>,
    keep: &HashSet<String>,
) {
    icons.retain(|id, _| keep.contains(id));
    let mut bytes: usize = icons.values().map(|icon| icon.bgra.len()).sum();
    let mut oldest: Vec<_> = icons.keys().cloned().collect();
    oldest.sort_by_key(|id| touched.get(id).copied());
    for id in oldest {
        if bytes <= RAW_BYTE_LIMIT && icons.len() <= RAW_ENTRY_LIMIT {
            break;
        }
        if let Some(icon) = icons.remove(&id) {
            bytes = bytes.saturating_sub(icon.bgra.len());
        }
    }
    touched.retain(|id, _| icons.contains_key(id));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leaving_viewport_releases_raw_references() {
        let mut icons = HashMap::from([
            (
                "a".into(),
                IconRaw {
                    w: 1,
                    h: 1,
                    bgra: vec![0; 4],
                },
            ),
            (
                "b".into(),
                IconRaw {
                    w: 1,
                    h: 1,
                    bgra: vec![0; 4],
                },
            ),
        ]);
        let mut touched = HashMap::new();
        trim_raw(&mut icons, &mut touched, &HashSet::from(["b".into()]));
        assert!(!icons.contains_key("a"));
        assert!(icons.contains_key("b"));
    }
    #[test]
    fn hard_entry_limit_survives_large_visible_set() {
        let mut icons: HashMap<_, _> = (0..800)
            .map(|n| {
                (
                    n.to_string(),
                    IconRaw {
                        w: 1,
                        h: 1,
                        bgra: vec![0; 4],
                    },
                )
            })
            .collect();
        let keep = icons.keys().cloned().collect();
        trim_raw(&mut icons, &mut HashMap::new(), &keep);
        assert_eq!(icons.len(), RAW_ENTRY_LIMIT);
    }
}
