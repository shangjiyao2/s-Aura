//! SHL-01：菜单 / 剪贴板 / 拖出共用的完整选择集。
//! 同父项保留 Explorer 父目录对象；混选只把绝对 PIDL 交给 ShellItemArray。

use windows::core::{w, Interface, GUID, HSTRING};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoTaskMemFree, IDataObject};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, BHID_SFUIObject, IContextMenu, IShellFolder, IShellItem, SHBindToParent,
    SHCreateDataObject, SHCreateItemFromIDList, SHCreateShellItemArrayFromIDLists,
    SHParseDisplayName, SICHINT_CANONICAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND,
};

/// 仅拥有绝对 PIDL；SHBindToParent 返回的 child PIDL 是借用，不能单独释放。
struct OwnedPidl(*mut ITEMIDLIST);

impl OwnedPidl {
    fn parse(id: &str) -> Result<Self, String> {
        let mut raw = std::ptr::null_mut();
        let result = unsafe { SHParseDisplayName(&HSTRING::from(id), None, &mut raw, 0, None) };
        // 先接管输出，再处理 HRESULT：失败时已返回的分配也不会泄漏。
        let owned = Self(raw);
        result.map_err(|e| format!("parse '{id}': {e}"))?;
        if owned.0.is_null() {
            return Err(format!("parse '{id}': null PIDL"));
        }
        Ok(owned)
    }
}

impl Drop for OwnedPidl {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CoTaskMemFree(Some(self.0 as *const _)) };
        }
    }
}

/// 与 Win32 解耦的验证 / 路由。T、P 均由容器拥有，任何错误都会正常 Drop。
struct CheckedSelection<T, P> {
    entries: Vec<(T, P)>,
    same_parent: bool,
}

fn read_selection<T, P>(
    ids: &[String],
    mut load: impl FnMut(&str) -> Result<(T, P), String>,
    mut equal_parent: impl FnMut(&P, &P) -> Result<bool, String>,
) -> Result<CheckedSelection<T, P>, String> {
    if ids.is_empty() {
        return Err("empty shell selection".into());
    }
    // 不跳过失败项，也不在发现不同父项后截断选择集。
    let entries: Vec<_> = ids.iter().map(|id| load(id)).collect::<Result<_, _>>()?;
    let first_parent = &entries[0].1;
    let mut same_parent = true;
    for (_, parent) in entries.iter().skip(1) {
        // 比较失败不是“相同”，即使此前已发现混选仍须传播错误。
        if !equal_parent(first_parent, parent)? {
            same_parent = false;
        }
    }
    Ok(CheckedSelection {
        entries,
        same_parent,
    })
}

impl<T, P> CheckedSelection<T, P> {
    fn bind<R>(
        &self,
        same: impl FnOnce(&[(T, P)]) -> Result<R, String>,
        mixed: impl FnOnce(&[(T, P)]) -> Result<R, String>,
    ) -> Result<R, String> {
        if self.same_parent {
            same(&self.entries)
        } else {
            // 聚合失败直接返回；严禁回退成首目录 + 其他目录的 child PIDL。
            mixed(&self.entries)
        }
    }
}

pub(super) struct ShellSelection(CheckedSelection<OwnedPidl, IShellItem>);

impl ShellSelection {
    pub(super) fn parse(ids: &[String]) -> Result<Self, String> {
        read_selection(
            ids,
            |id| unsafe {
                let pidl = OwnedPidl::parse(id)?;
                let item: IShellItem = SHCreateItemFromIDList(pidl.0)
                    .map_err(|e| format!("shell item '{id}': {e}"))?;
                let parent = item
                    .GetParent()
                    .map_err(|e| format!("parent of '{id}': {e}"))?;
                Ok((pidl, parent))
            },
            |first, other| unsafe {
                // canonical 身份比较，不比较 COM 指针、显示名或路径前缀。
                first
                    .Compare(other, SICHINT_CANONICAL.0 as u32)
                    .map(|order| order == 0)
                    .map_err(|e| format!("compare selection parents: {e}"))
            },
        )
        .map(Self)
    }

    pub(super) fn context_menu(&self, owner: HWND) -> Result<IContextMenu, String> {
        self.0.bind(
            |entries| unsafe { parent_object(entries, owner) },
            |entries| unsafe { absolute_object(entries, &BHID_SFUIObject) },
        )
    }

    pub(super) fn data_object(&self) -> Result<IDataObject, String> {
        self.0.bind(
            |entries| unsafe {
                // FIX-023：同父项维持原父文件夹对象，保留 CF_HDROP 等全套格式。
                match parent_object(entries, HWND(std::ptr::null_mut())) {
                    Ok(object) => Ok(object),
                    Err(e) => {
                        tracing::warn!(error = %e, "folder data object failed, falling back");
                        let pidls = absolute_pidls(entries);
                        SHCreateDataObject(None, Some(&pidls), None)
                            .map_err(|e| format!("SHCreateDataObject: {e}"))
                    }
                }
            },
            |entries| unsafe { absolute_object(entries, &BHID_DataObject) },
        )
    }
}

/// 仅供验证为 same_parent 的分支调用，输入项及其 PIDL 在接口构建期间一直存活。
unsafe fn parent_object<T: Interface>(
    entries: &[(OwnedPidl, IShellItem)],
    owner: HWND,
) -> Result<T, String> {
    let mut folder: Option<IShellFolder> = None;
    let mut children = Vec::with_capacity(entries.len());
    for (pidl, _) in entries {
        let mut child = std::ptr::null_mut();
        let bound: IShellFolder =
            SHBindToParent(pidl.0, Some(&mut child)).map_err(|e| format!("SHBindToParent: {e}"))?;
        if child.is_null() {
            return Err("SHBindToParent: null child PIDL".into());
        }
        if folder.is_none() {
            folder = Some(bound);
        }
        children.push(child as *const _);
    }
    folder
        .ok_or("empty shell selection")?
        .GetUIObjectOf(owner, &children, None)
        .map_err(|e| format!("GetUIObjectOf: {e}"))
}

fn absolute_pidls(entries: &[(OwnedPidl, IShellItem)]) -> Vec<*const ITEMIDLIST> {
    entries.iter().map(|(pidl, _)| pidl.0 as *const _).collect()
}

unsafe fn absolute_object<T: Interface>(
    entries: &[(OwnedPidl, IShellItem)],
    handler: &GUID,
) -> Result<T, String> {
    let pidls = absolute_pidls(entries);
    // SDK 接口明确接收 PCIDLIST_ABSOLUTE_ARRAY；不剥离父路径，也不传 child PIDL。
    let array = SHCreateShellItemArrayFromIDLists(&pidls)
        .map_err(|e| format!("aggregate absolute selection: {e}"))?;
    // 返回接口具有自己的 COM 引用；array 与 PIDL 仍存活到绑定完成。
    array
        .BindToHandler(None, handler)
        .map_err(|e| format!("mixed selection handler unavailable: {e}"))
}

pub(super) fn show_selection_error(owner: Option<HWND>, error: &str) {
    let message = HSTRING::from(format!(
        "无法安全处理全部选中项，操作已取消。\n请按文件夹分别选择后重试。\n\n{error}"
    ));
    unsafe {
        MessageBoxW(
            owner,
            &message,
            w!("s-Aura"),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::read_selection;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    }

    struct Tracked {
        id: usize,
        drops: Rc<RefCell<Vec<usize>>>,
    }

    impl Drop for Tracked {
        fn drop(&mut self) {
            self.drops.borrow_mut().push(self.id);
        }
    }

    fn tracked(id: usize, drops: &Rc<RefCell<Vec<usize>>>) -> Tracked {
        Tracked {
            id,
            drops: drops.clone(),
        }
    }

    fn assert_dropped(drops: &Rc<RefCell<Vec<usize>>>, expected: &[usize]) {
        let mut actual = drops.borrow().clone();
        actual.sort_unstable();
        assert_eq!(actual, expected);
    }

    #[test]
    fn same_parent_uses_identity_not_parent_instance() {
        // 不同 parent 实例表示同一 canonical 身份，应继续使用父目录对象。
        let selection = read_selection(
            &ids(&["user/a.txt", "user/b.txt"]),
            |id| Ok((id.to_string(), (7, id.to_string()))),
            |a, b| Ok(a.0 == b.0),
        )
        .unwrap();
        let result = selection
            .bind(
                |entries| Ok(entries.len()),
                |_| panic!("same parent must keep the existing parent-object route"),
            )
            .unwrap();
        assert_eq!(result, 2);
    }

    #[test]
    fn different_parents_with_same_leaf_keep_all_absolute_items() {
        let names = ids(&["user/a.txt", "public/a.txt"]);
        let selection = read_selection(
            &names,
            |id| Ok((id.to_string(), id.split('/').next().unwrap().to_string())),
            |a, b| Ok(a == b),
        )
        .unwrap();
        let result = selection
            .bind(
                |_| panic!("mixed parents must never reach GetUIObjectOf on the first parent"),
                |entries| Ok(entries.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>()),
            )
            .unwrap();
        assert_eq!(result, names);
    }

    #[test]
    fn late_parent_difference_aggregates_the_whole_selection() {
        let selection = read_selection(
            &ids(&["user/a", "user/b", "public/c"]),
            |id| Ok((id.to_string(), id.split('/').next().unwrap().to_string())),
            |a, b| Ok(a == b),
        )
        .unwrap();
        assert_eq!(
            selection
                .bind(
                    |_| panic!("the third item must not be omitted"),
                    |entries| Ok(entries.len()),
                )
                .unwrap(),
            3
        );
    }

    #[test]
    fn single_item_needs_no_parent_comparison() {
        let selection = read_selection(
            &ids(&["one"]),
            |_| Ok(((), ())),
            |_, _| panic!("no second parent"),
        )
        .unwrap();
        assert!(selection.same_parent);
    }

    #[test]
    fn empty_selection_is_rejected_before_loading() {
        let result = read_selection::<(), ()>(
            &[],
            |_| panic!("empty input must not reach the loader"),
            |_, _| panic!("empty input must not reach the comparator"),
        );
        assert_eq!(result.err().as_deref(), Some("empty shell selection"));
    }

    #[test]
    fn resolution_error_releases_previous_items_and_current_guards() {
        let drops = Rc::new(RefCell::new(Vec::new()));
        let result = read_selection(
            &ids(&["0", "1", "2"]),
            |id| {
                let index = id.parse::<usize>().unwrap();
                let item = tracked(index, &drops);
                let parent = tracked(index + 10, &drops);
                if index == 2 {
                    return Err("resolve failed".into());
                }
                Ok((item, parent))
            },
            |_, _| panic!("resolution failure must stop before validation"),
        );
        assert_eq!(result.err().as_deref(), Some("resolve failed"));
        assert_dropped(&drops, &[0, 1, 2, 10, 11, 12]);
    }

    #[test]
    fn comparison_error_after_mismatch_aborts_and_releases_every_item() {
        let drops = Rc::new(RefCell::new(Vec::new()));
        let mut comparisons = 0;
        let result = read_selection(
            &ids(&["0", "1", "2"]),
            |id| {
                let index = id.parse::<usize>().unwrap();
                Ok((tracked(index, &drops), tracked(index + 10, &drops)))
            },
            |_, _| {
                comparisons += 1;
                if comparisons == 1 {
                    Ok(false)
                } else {
                    Err("compare failed".into())
                }
            },
        );
        assert_eq!(comparisons, 2);
        assert_eq!(result.err().as_deref(), Some("compare failed"));
        assert_dropped(&drops, &[0, 1, 2, 10, 11, 12]);
    }

    #[test]
    fn aggregate_error_never_falls_back_to_the_first_parent() {
        let drops = Rc::new(RefCell::new(Vec::new()));
        let result: Result<(), String> = {
            let selection = read_selection(
                &ids(&["0", "1"]),
                |id| {
                    let index = id.parse::<usize>().unwrap();
                    Ok((tracked(index, &drops), tracked(index + 10, &drops)))
                },
                |_, _| Ok(false),
            )
            .unwrap();
            selection.bind(
                |_| panic!("unsafe parent fallback must not run"),
                |_| Err("aggregate unavailable".into()),
            )
        };
        assert_eq!(result.err().as_deref(), Some("aggregate unavailable"));
        assert_dropped(&drops, &[0, 1, 10, 11]);
    }

    #[test]
    fn successful_selection_keeps_resources_until_dropped() {
        let drops = Rc::new(RefCell::new(Vec::new()));
        let selection = read_selection(
            &ids(&["0", "1"]),
            |id| {
                let index = id.parse::<usize>().unwrap();
                Ok((tracked(index, &drops), tracked(index + 10, &drops)))
            },
            |_, _| Ok(true),
        )
        .unwrap();
        assert!(drops.borrow().is_empty());
        assert_eq!(
            selection
                .bind(|entries| Ok(entries.len()), |_| panic!())
                .unwrap(),
            2
        );
        assert!(drops.borrow().is_empty());
        drop(selection);
        assert_dropped(&drops, &[0, 1, 10, 11]);
    }
}
