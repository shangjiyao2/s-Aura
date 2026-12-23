//! DND-02：只把已完成的 IFileOperation 项当作导入成功；不以预测路径确认移动。

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use windows::core::{implement, HRESULT, PCWSTR};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem, SIGDN_FILESYSPATH,
};

#[derive(Default)]
struct TransferReceipt {
    targets: HashMap<String, Option<String>>,
    error: Option<String>,
}

impl TransferReceipt {
    fn expect(&mut self, source: String) {
        self.targets.entry(source).or_insert(None);
    }

    fn record(&mut self, source: &str, target: Result<String, String>) {
        match target {
            Ok(path) => {
                if let Some(slot) = self.targets.get_mut(source) {
                    *slot = Some(path);
                }
            }
            Err(error) => self.fail(error),
        }
    }

    fn fail(&mut self, error: String) {
        self.error.get_or_insert(error);
    }

    fn completed_target(&self, source: &str, aborted: bool) -> Result<String, String> {
        self.finish(aborted)?
            .remove(source)
            .ok_or_else(|| format!("missing completed transfer: {source}"))
    }

    fn finish(&self, aborted: bool) -> Result<HashMap<String, String>, String> {
        if aborted {
            return Err("file transfer cancelled or only partially completed".into());
        }
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        self.targets
            .iter()
            .map(|(source, target)| {
                target
                    .clone()
                    .map(|target| (source.clone(), target))
                    .ok_or_else(|| format!("file transfer did not complete: {source}"))
            })
            .collect()
    }
}

/// 路径只作回调身份核对；返回给调用方的目标必须来自 PostMove/CopyItem。
pub(super) struct TransferObserver {
    receipt: Arc<Mutex<TransferReceipt>>,
    pub sink: IFileOperationProgressSink,
}

impl TransferObserver {
    pub fn new() -> Self {
        let receipt = Arc::new(Mutex::new(TransferReceipt::default()));
        let sink = TransferSink {
            receipt: receipt.clone(),
        }
        .into();
        Self { receipt, sink }
    }

    pub fn expect(&self, source: &IShellItem) -> Result<String, String> {
        let path = item_path(source)?;
        self.receipt.lock().expect(path.clone());
        Ok(path)
    }

    pub fn finish(&self, aborted: bool) -> Result<HashMap<String, String>, String> {
        self.receipt.lock().finish(aborted)
    }

    pub fn completed_target(&self, source: &str, aborted: bool) -> Result<String, String> {
        self.receipt.lock().completed_target(source, aborted)
    }
}

fn item_path(item: &IShellItem) -> Result<String, String> {
    unsafe {
        let path = item
            .GetDisplayName(SIGDN_FILESYSPATH)
            .map_err(|e| e.to_string())?;
        if path.is_null() {
            return Err("Shell returned an empty transfer path".into());
        }
        let text = String::from_utf16_lossy(path.as_wide());
        CoTaskMemFree(Some(path.as_ptr() as *const _));
        if text.is_empty() {
            Err("Shell returned an empty transfer path".into())
        } else {
            Ok(text)
        }
    }
}

#[implement(IFileOperationProgressSink)]
struct TransferSink {
    receipt: Arc<Mutex<TransferReceipt>>,
}

impl TransferSink_Impl {
    fn completed(
        &self,
        item: windows::core::Ref<'_, IShellItem>,
        result: HRESULT,
        target: windows::core::Ref<'_, IShellItem>,
    ) {
        // 不在 COM 调用期间持锁；Shell 的回调可重入。
        let source = item
            .as_ref()
            .ok_or("missing transfer source")
            .and_then(|i| item_path(i).map_err(|_| "cannot identify transfer source"));
        let source = match source {
            Ok(source) => source,
            Err(error) => {
                self.receipt.lock().fail(error.into());
                return;
            }
        };
        let target = result
            .ok()
            .map_err(|e| format!("transfer '{source}': {e}"))
            .and_then(|_| {
                target
                    .as_ref()
                    .ok_or_else(|| format!("transfer skipped: {source}"))
            })
            .and_then(item_path);
        self.receipt.lock().record(&source, target);
    }
}

impl IFileOperationProgressSink_Impl for TransferSink_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, result: HRESULT) -> windows::core::Result<()> {
        if let Err(error) = result.ok() {
            self.receipt.lock().fail(error.to_string());
        }
        Ok(())
    }
    fn PreRenameItem(
        &self,
        _: u32,
        _: windows::core::Ref<'_, IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        item: windows::core::Ref<'_, IShellItem>,
        _: &PCWSTR,
        result: HRESULT,
        target: windows::core::Ref<'_, IShellItem>,
    ) -> windows::core::Result<()> {
        self.completed(item, result, target);
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: windows::core::Ref<'_, IShellItem>,
        _: windows::core::Ref<'_, IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        item: windows::core::Ref<'_, IShellItem>,
        _: windows::core::Ref<'_, IShellItem>,
        _: &PCWSTR,
        result: HRESULT,
        target: windows::core::Ref<'_, IShellItem>,
    ) -> windows::core::Result<()> {
        self.completed(item, result, target);
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: windows::core::Ref<'_, IShellItem>,
        _: windows::core::Ref<'_, IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        item: windows::core::Ref<'_, IShellItem>,
        _: windows::core::Ref<'_, IShellItem>,
        _: &PCWSTR,
        result: HRESULT,
        target: windows::core::Ref<'_, IShellItem>,
    ) -> windows::core::Result<()> {
        self.completed(item, result, target);
        Ok(())
    }
    fn PreDeleteItem(
        &self,
        _: u32,
        _: windows::core::Ref<'_, IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        _: windows::core::Ref<'_, IShellItem>,
        _: HRESULT,
        _: windows::core::Ref<'_, IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreNewItem(
        &self,
        _: u32,
        _: windows::core::Ref<'_, IShellItem>,
        _: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: windows::core::Ref<'_, IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: windows::core::Ref<'_, IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::TransferReceipt;

    #[test]
    fn rename_requires_a_completed_target_even_if_perform_succeeded() {
        let mut receipt = TransferReceipt::default();
        receipt.expect("a.txt".into());
        assert!(receipt.completed_target("a.txt", false).is_err());
        receipt.record("a.txt", Ok("b (2).txt".into()));
        assert_eq!(
            receipt.completed_target("a.txt", false).unwrap(),
            "b (2).txt"
        );
        assert!(receipt.completed_target("a.txt", true).is_err());
    }

    #[test]
    fn skipped_rename_never_yields_a_predicted_existing_destination() {
        let mut receipt = TransferReceipt::default();
        receipt.expect("a.txt".into());
        receipt.record("a.txt", Err("rename skipped".into()));
        assert!(receipt.completed_target("a.txt", false).is_err());
        assert!(receipt.completed_target("b.txt", false).is_err());
    }

    #[test]
    fn successful_transfer_uses_actual_conflict_resolved_path() {
        let mut receipt = TransferReceipt::default();
        receipt.expect("source/a.txt".into());
        receipt.record("source/a.txt", Ok("target/a (2).txt".into()));
        assert_eq!(
            receipt.finish(false).unwrap()["source/a.txt"],
            "target/a (2).txt"
        );
    }

    #[test]
    fn missing_callback_is_not_success() {
        let mut receipt = TransferReceipt::default();
        receipt.expect("source/a.txt".into());
        assert!(receipt.finish(false).is_err());
    }

    #[test]
    fn skipped_or_failed_item_prevents_success() {
        let mut receipt = TransferReceipt::default();
        receipt.expect("a".into());
        receipt.expect("b".into());
        receipt.record("a", Ok("target/a".into()));
        receipt.record("b", Err("skipped".into()));
        assert_eq!(receipt.finish(false).unwrap_err(), "skipped");
    }

    #[test]
    fn aborted_operation_is_not_success_even_with_callbacks() {
        let mut receipt = TransferReceipt::default();
        receipt.expect("a".into());
        receipt.record("a", Ok("target/a".into()));
        assert!(receipt.finish(true).is_err());
    }

    #[test]
    fn recursive_child_does_not_complete_a_selected_root() {
        let mut receipt = TransferReceipt::default();
        receipt.expect("folder".into());
        receipt.record("folder/child", Ok("target/child".into()));
        assert!(receipt.finish(false).is_err());
        receipt.record("folder", Ok("target/folder".into()));
        assert_eq!(receipt.finish(false).unwrap().len(), 1);
    }

    #[test]
    fn nested_failure_cannot_be_hidden_by_successful_root() {
        let mut receipt = TransferReceipt::default();
        receipt.expect("folder".into());
        receipt.record("folder/child", Err("child transfer failed".into()));
        receipt.record("folder", Ok("target/folder".into()));
        assert!(receipt.finish(false).is_err());
    }

    #[test]
    fn repeated_callback_does_not_hide_missing_other_item() {
        let mut receipt = TransferReceipt::default();
        receipt.expect("a".into());
        receipt.expect("b".into());
        receipt.record("a", Ok("target/a".into()));
        receipt.record("a", Ok("target/a".into()));
        assert!(receipt.finish(false).is_err());
    }
}
