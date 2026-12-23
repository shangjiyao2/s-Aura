//! FenceModel（T7-2）：layoutStore/规则引擎/对账逻辑的 Rust 移植。
//! 与 layout.json / rules.json 契约完全一致（serde camelCase 同源类型）。

use std::collections::{HashMap, HashSet};

use crate::config::{Anchor, DesktopItem, FenceConfig, FenceSize, Layout, Rule};

pub const TITLEBAR_H: f32 = 28.0;
const MIN_W: f64 = 160.0;
const MIN_H: f64 = 120.0;

/// 栅栏层文案（zh/en，T7-7 全量化之前先覆盖模型所需）。
pub fn tr(lang: &str, key: &str) -> String {
    let zh = matches!(lang, l if !l.starts_with("en"));
    match (key, zh) {
        ("unassigned", true) => "未分组".into(),
        ("unassigned", false) => "Unassigned".into(),
        ("newFence", true) => "新建栅栏".into(),
        ("newFence", false) => "New Fence".into(),
        ("apps", true) => "程序".into(),
        ("apps", false) => "Apps".into(),
        ("documents", true) => "文档".into(),
        ("documents", false) => "Documents".into(),
        ("pictures", true) => "图片".into(),
        ("pictures", false) => "Pictures".into(),
        ("videos", true) => "视频".into(),
        ("videos", false) => "Videos".into(),
        ("archives", true) => "压缩包".into(),
        ("archives", false) => "Archives".into(),
        ("folders", true) => "文件夹".into(),
        ("folders", false) => "Folders".into(),
        ("rename", true) => "重命名".into(),
        ("rename", false) => "Rename".into(),
        ("collapse", true) => "折叠".into(),
        ("collapse", false) => "Collapse".into(),
        ("expand", true) => "展开".into(),
        ("expand", false) => "Expand".into(),
        ("newFenceHere", true) => "在此处新建栅栏".into(),
        ("newFenceHere", false) => "New fence here".into(),
        ("deleteFence", true) => "删除栅栏".into(),
        ("deleteFence", false) => "Delete fence".into(),
        ("deleted", true) => "已删除栅栏，图标已移入未分组".into(),
        ("deleted", false) => "Fence deleted, icons moved to Unassigned".into(),
        ("undo", true) => "撤销".into(),
        ("undo", false) => "Undo".into(),
        ("tileView", true) => "平铺视图".into(),
        ("tileView", false) => "Tile view".into(),
        ("detailsView", true) => "详情视图".into(),
        ("detailsView", false) => "Details view".into(),
        ("iconsView", true) => "图标视图".into(),
        ("iconsView", false) => "Icon view".into(),
        ("refresh", true) => "刷新".into(),
        ("refresh", false) => "Refresh".into(),
        ("settings", true) => "设置".into(),
        ("settings", false) => "Settings".into(),
        ("previewOrganization", true) => "预览整理".into(),
        ("previewOrganization", false) => "Preview organization".into(),
        ("opening", true) => "正在打开…".into(),
        ("opening", false) => "Opening…".into(),
        ("launchFailed", true) => "打开失败，请重试".into(),
        ("launchFailed", false) => "Could not open. Try again.".into(),
        ("saveFailed", true) => "保存失败，请重试".into(),
        ("saveFailed", false) => "Could not save. Try again.".into(),
        ("presetSize", true) => "预设大小".into(),
        ("presetSize", false) => "Preset size".into(),
        ("sizeSmall", true) => "小".into(),
        ("sizeSmall", false) => "Small".into(),
        ("sizeMedium", true) => "中".into(),
        ("sizeMedium", false) => "Medium".into(),
        ("sizeLarge", true) => "大".into(),
        ("sizeLarge", false) => "Large".into(),
        ("dockEdge", true) => "贴边收纳".into(),
        ("dockEdge", false) => "Dock to edge".into(),
        ("dockLeft", true) => "靠左".into(),
        ("dockLeft", false) => "Left".into(),
        ("dockRight", true) => "靠右".into(),
        ("dockRight", false) => "Right".into(),
        ("dockTop", true) => "靠上".into(),
        ("dockTop", false) => "Top".into(),
        ("undock", true) => "取消贴边".into(),
        ("undock", false) => "Undock".into(),
        ("dockStyleMenu", true) => "收纳方式".into(),
        ("dockStyleMenu", false) => "Dock style".into(),
        ("dockSlide", true) => "细条（QQ 式）".into(),
        ("dockSlide", false) => "Thin strip".into(),
        ("dockDrawer", true) => "标题条（抽屉式）".into(),
        ("dockDrawer", false) => "Title bar (drawer)".into(),
        ("newPortal", true) => "新建文件夹传送门…".into(),
        ("newPortal", false) => "New folder portal…".into(),
        ("convertToPortal", true) => "转换为文件夹传送门…".into(),
        ("convertToPortal", false) => "Convert to folder portal…".into(),
        ("changePortalFolder", true) => "更换文件夹…".into(),
        ("changePortalFolder", false) => "Change folder…".into(),
        ("convertToFence", true) => "转换回普通栅栏".into(),
        ("convertToFence", false) => "Convert to regular fence".into(),
        ("portalSortMenu", true) => "排序方式".into(),
        ("portalSortMenu", false) => "Sort by".into(),
        ("sortName", true) => "名称".into(),
        ("sortName", false) => "Name".into(),
        ("sortMtime", true) => "修改时间".into(),
        ("sortMtime", false) => "Date modified".into(),
        ("sortType", true) => "类型".into(),
        ("sortType", false) => "Type".into(),
        ("sortSize", true) => "大小".into(),
        ("sortSize", false) => "Size".into(),
        ("portalUnavailable", true) => "文件夹不可用".into(),
        ("portalUnavailable", false) => "Folder unavailable".into(),
        ("portalConverted", true) => "已转换为传送门，原图标已移入未分组".into(),
        ("portalConverted", false) => "Converted to portal, icons moved to Unassigned".into(),
        ("portalTruncated", true) => "已显示前 500 项".into(),
        ("portalTruncated", false) => "Showing first 500 items".into(),
        ("createPortalHere", true) => "创建文件夹传送门".into(),
        ("createPortalHere", false) => "Create folder portal".into(),
        ("moveToDesktop", true) => "移动到桌面".into(),
        ("moveToDesktop", false) => "Move to desktop".into(),
        ("copyToDesktop", true) => "复制到桌面".into(),
        ("copyToDesktop", false) => "Copy to desktop".into(),
        (k, _) => k.into(),
    }
}

/// "@category:xxx" 令牌 → 本地化标题；其余原样。
pub fn resolve_fence_title(target: &str, lang: &str) -> String {
    if let Some(key) = target.strip_prefix("@category:") {
        tr(lang, key)
    } else {
        target.into()
    }
}

/// 规则匹配：有序、首条命中；虚拟项不参与。
pub fn match_rule<'r>(item: &DesktopItem, rules: &'r [Rule]) -> Option<&'r Rule> {
    if item.kind == "virtual" {
        return None;
    }
    rules.iter().find(|r| {
        r.enabled
            && if r.match_folders {
                item.kind == "folder"
            } else {
                !item.ext.is_empty() && r.exts.iter().any(|e| e == &item.ext)
            }
    })
}

#[derive(Clone)]
pub struct Model {
    /// fingerprint → 该显示器的栅栏列表
    pub monitors: HashMap<String, Vec<FenceConfig>>,
    pub unassigned_id: Option<String>,
    /// 收养清退的孤儿分区
    pub retire: Vec<String>,
    pub primary_fp: String,
    /// 主屏逻辑尺寸（锚点换算）
    pub primary_logical: (f32, f32),
    pub monitor_logical:HashMap<String,(f32,f32)>,
    pub screens:Vec<crate::config::topology::Screen>,
    pub topology:crate::config::topology::TopologyState,
    pub lang: String,
    /// 关闭时无归属图标留在自由桌面，仅显式手动操作改变归属。
    pub auto_arrange: bool,
}

impl Model {
    /// 初始化：孤儿收养 + 去重自愈 + 未分组保障 + 规则对账（移植自 layoutStore.init）。
    #[allow(dead_code)]
    pub fn init(
        layout: &Layout,
        online_fps: &[String],
        primary_fp: &str,
        primary_logical: (f32, f32),
        items: &HashMap<String, DesktopItem>,
        rules: &[Rule],
        lang: &str,
    ) -> Self {
        Self::init_with_auto_arrange(
            layout, online_fps, primary_fp, primary_logical, items, rules, lang, true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn init_with_auto_arrange(
        layout: &Layout,
        online_fps: &[String],
        primary_fp: &str,
        primary_logical: (f32, f32),
        items: &HashMap<String, DesktopItem>,
        rules: &[Rule],
        lang: &str,
        auto_arrange: bool,
    ) -> Self {
        let mut monitors: HashMap<String, Vec<FenceConfig>> = HashMap::new();
        for fp in online_fps {
            monitors.insert(
                fp.clone(),
                layout.monitors.get(fp).map(|m| m.fences.clone()).unwrap_or_default(),
            );
        }
        let mut unassigned_id = layout.unassigned_fence_id.clone();
        let mut retire = Vec::new();

        // 孤儿收养（FIX-005 语义）
        {
            let online: HashSet<&String> = online_fps.iter().collect();
            let primary = monitors.entry(primary_fp.to_string()).or_default();
            for (fp, section) in &layout.monitors {
                if !online.contains(fp) {
                    primary.extend(section.fences.iter().cloned());
                    retire.push(fp.clone());
                }
            }
        }

        let mut model = Self {
            monitors,
            unassigned_id,
            retire,
            primary_fp: primary_fp.to_string(),
            primary_logical,
            monitor_logical:HashMap::new(),
            screens:Vec::new(),
            topology:layout.topology.clone(),
            lang: lang.to_string(),
            auto_arrange,
        };
        unassigned_id = model.unassigned_id.clone();
        // 所有屏幕都清理失效身份，避免绘制过滤后与交互格位错位（NC-01）。
        model.retain_live_items(items);

        // 去重自愈（栅栏 id / 图标单一归属，未分组优先认领；同名空壳丢弃）
        {
            let primary = model.monitors.get_mut(primary_fp).unwrap();
            let mut seen_fence = HashSet::new();
            primary.retain(|f| seen_fence.insert(f.id.clone()));
            // v1.2 传送门栏 items 恒空（内容派生自文件夹），防御性清空脏数据
            for f in primary.iter_mut() {
                if f.portal_path.is_some() && !f.items.is_empty() {
                    f.items.clear();
                }
            }
            let mut order: Vec<usize> = (0..primary.len()).collect();
            order.sort_by_key(|&i| {
                if Some(&primary[i].id) == unassigned_id.as_ref() { 0 } else { 1 }
            });
            let mut seen_item = HashSet::new();
            let mut kept: HashMap<String, Vec<String>> = HashMap::new();
            for &i in &order {
                let f = &primary[i];
                kept.insert(
                    f.id.clone(),
                    f.items
                        .iter()
                        .filter(|id| items.contains_key(*id) && seen_item.insert((*id).clone()))
                        .cloned()
                        .collect(),
                );
            }
            for f in primary.iter_mut() {
                f.items = kept.remove(&f.id).unwrap_or_default();
            }
            let mut title_count: HashMap<String, usize> = HashMap::new();
            for f in primary.iter() {
                *title_count.entry(f.title.clone()).or_default() += 1;
            }
            primary.retain(|f| {
                !f.items.is_empty()
                    || f.portal_path.is_some()
                    || Some(&f.id) == unassigned_id.as_ref()
                    || title_count[&f.title] <= 1
            });
        }

        // 自动整理关闭时不创建兜底栏、不改变已有手动归属。
        if model.auto_arrange {
            model.ensure_unassigned();
            model.reconcile(items, rules);
        }
        model
    }

    #[allow(dead_code)]
    pub fn primary_fences(&self) -> &Vec<FenceConfig> {
        self.monitors.get(&self.primary_fp).unwrap()
    }

    /// 默认栏必须始终指向主屏上的有效普通栏（LAY-01）。
    fn ensure_unassigned(&mut self) -> bool {
        let lang = self.lang.clone();
        let uid = self.unassigned_id.clone();
        let primary = self.monitors.get_mut(&self.primary_fp).unwrap();
        let exists = uid
            .as_ref()
            .map(|id| primary.iter().any(|f| &f.id == id && f.portal_path.is_none()))
            .unwrap_or(false);
        if !exists {
            let f = FenceConfig {
                id: uuid::Uuid::new_v4().to_string(),
                title: tr(&lang, "unassigned"),
                anchor: Anchor { x_pct: 0.66, y_pct: 0.08 },
                size: FenceSize { w: 420.0, h: 380.0 },
                collapsed: false,
                items: Vec::new(),
                view_mode: crate::config::default_view_mode(),
                dock: None,
                dock_style: None,
                portal_path: None,
                portal_sort: None,
            };
            self.unassigned_id = Some(f.id.clone());
            primary.push(f);
        }
        !exists
    }

    pub fn is_unassigned(&self, id: &str) -> bool {
        self.unassigned_id.as_deref() == Some(id)
    }

    pub fn is_assigned(&self, id: &str) -> bool {
        self.monitors.values().flat_map(|fences| fences.iter()).any(|f| {
            f.portal_path.is_none() && f.items.iter().any(|item| item == id)
        })
    }

    /// 从普通栅栏释放图标，恢复自由桌面归属，不创建未分组栏。
    pub fn release_items(&mut self, ids: &[String]) {
        let released: HashSet<&String> = ids.iter().collect();
        for fences in self.monitors.values_mut() {
            for f in fences {
                f.items.retain(|id| !released.contains(id));
            }
        }
    }

    /// 启动、刷新和撤销共用：保持各屏普通栏的有效顺序，传送门不托管桌面 ID。
    pub fn retain_live_items(&mut self, items: &HashMap<String, DesktopItem>) -> bool {
        let mut changed = false;
        for fences in self.monitors.values_mut() {
            for f in fences {
                let before = f.items.len();
                if f.portal_path.is_some() {
                    f.items.clear();
                } else {
                    f.items.retain(|id| items.contains_key(id));
                }
                changed |= before != f.items.len();
            }
        }
        changed
    }

    /// 对账：无归属图标按规则归位（目标栅栏不存在时级联新建）。返回是否有变化。
    pub fn reconcile(
        &mut self,
        items: &HashMap<String, DesktopItem>,
        rules: &[Rule],
    ) -> bool {
        if !self.auto_arrange {
            return false;
        }
        let repaired_default = self.ensure_unassigned();
        let claimed: HashSet<String> = self
            .monitors
            .values()
            .flat_map(|fs| fs.iter().flat_map(|f| f.items.iter().cloned()))
            .collect();
        let mut strays: Vec<&DesktopItem> = items
            .values()
            .filter(|i| !claimed.contains(&i.id))
            .collect();
        if strays.is_empty() {
            return repaired_default;
        }
        strays.sort_by(|a, b| a.display_name.cmp(&b.display_name));
        let lang = self.lang.clone();
        let unassigned = self.unassigned_id.clone();
        let primary = self.monitors.get_mut(&self.primary_fp).unwrap();
        let mut cascade = primary.len();
        for item in strays {
            let target_id = if let Some(rule) = match_rule(item, rules) {
                let title = resolve_fence_title(&rule.target_fence, &lang);
                // 传送门栏不作规则分派目标（同名时跳过，v1.2）
                if let Some(f) = primary
                    .iter()
                    .find(|f| f.title == title && f.portal_path.is_none())
                {
                    f.id.clone()
                } else {
                    let f = FenceConfig {
                        id: uuid::Uuid::new_v4().to_string(),
                        title,
                        anchor: Anchor {
                            x_pct: (0.02 + cascade as f64 * 0.03).min(0.6),
                            y_pct: (0.05 + cascade as f64 * 0.04).min(0.5),
                        },
                        size: FenceSize { w: 320.0, h: 260.0 },
                        collapsed: false,
                        items: Vec::new(),
                        view_mode: crate::config::default_view_mode(),
                        dock: None,
                        dock_style: None,
                        portal_path: None,
                        portal_sort: None,
                    };
                    cascade += 1;
                    let id = f.id.clone();
                    primary.push(f);
                    id
                }
            } else if let Some(uid) = &unassigned {
                uid.clone()
            } else {
                continue;
            };
            if let Some(f) = primary.iter_mut().find(|f| f.id == target_id) {
                f.items.push(item.id.clone());
            }
        }
        true
    }

    /// 移除已删除的图标；随后按规则对账新增。返回是否变化。
    pub fn apply_items_changed(
        &mut self,
        removed: &[String],
        items: &HashMap<String, DesktopItem>,
        rules: &[Rule],
    ) -> bool {
        let removed_set: HashSet<&String> = removed.iter().collect();
        let mut changed = false;
        for fences in self.monitors.values_mut() {
            for f in fences.iter_mut() {
                let before = f.items.len();
                f.items.retain(|i| !removed_set.contains(i));
                changed |= f.items.len() != before;
            }
        }
        changed |= self.retain_live_items(items);
        changed |= self.reconcile(items, rules);
        changed
    }

    /// 一键整理（T4-2 语义）：清空归属（虚拟项保留）后全量按规则分派。
    pub fn arrange_all(
        &mut self,
        items: &HashMap<String, DesktopItem>,
        rules: &[Rule],
    ) {
        for fences in self.monitors.values_mut() {
            for f in fences.iter_mut() {
                f.items.retain(|id| {
                    items.get(id).map(|i| i.kind == "virtual").unwrap_or(false)
                });
            }
        }
        // 用户主动“一键整理”仍可执行一次，不改变自动整理设置。
        let auto_arrange = self.auto_arrange;
        self.auto_arrange = true;
        self.reconcile(items, rules);
        self.auto_arrange = auto_arrange;
    }

    /// 重命名后的 id 替换（乐观预测，watcher 校正兜底）。
    pub fn replace_item_id(&mut self, old: &str, new: &str) {
        for fences in self.monitors.values_mut() {
            for f in fences.iter_mut() {
                for i in f.items.iter_mut() {
                    if i == old {
                        *i = new.to_string();
                    }
                }
            }
        }
    }

    /// 栅栏矩形（逻辑像素）。贴边栅栏强制吸附所在边（展开位即贴边位）。
    pub fn fence_rect(&self, f: &FenceConfig) -> (f32, f32, f32, f32) {
        let (lw, lh) = self.monitors.iter().find(|(_,fs)|fs.iter().any(|item|item.id==f.id))
            .map(|(fp,_)|self.monitor_size(fp)).unwrap_or(self.primary_logical);
        let h = if f.collapsed { TITLEBAR_H } else { f.size.h as f32 };
        let h = h.max(if f.collapsed { TITLEBAR_H } else { MIN_H as f32 }).min(lh);
        let w = (f.size.w as f32).max(MIN_W as f32).min(lw);
        let mut x = ((f.anchor.x_pct as f32) * lw).clamp(0.,(lw-w).max(0.));
        let mut y = ((f.anchor.y_pct as f32) * lh).clamp(0.,(lh-h).max(0.));
        match f.dock.as_deref() {
            Some("left") => x = 0.0,
            Some("right") => x = (lw - w).max(0.0),
            Some("top") => y = 0.0,
            _ => {}
        }
        (x, y, w, h)
    }

    fn fences_mut(&mut self, fp: &str) -> Option<&mut Vec<FenceConfig>> {
        self.monitors.get_mut(fp)
    }

    fn monitor_size(&self,fp:&str)->(f32,f32){self.monitor_logical.get(fp).copied().unwrap_or(self.primary_logical)}
    pub fn set_screens(&mut self,screens:&[crate::config::topology::Screen]) {
        self.screens=screens.to_vec();
        self.monitor_logical=screens.iter().map(|s|(s.id.clone(),(s.width as f32,s.height as f32))).collect();
    }

    /// 拖动栅栏：10px 网格吸附 + 12px 贴边 + 屏内钳制（移植自 layoutStore.moveFence）。
    pub fn move_fence(&mut self, fp: &str, id: &str, x: f32, y: f32, snap_grid: bool) {
        let (lw, lh) = self.monitor_size(fp);
        let Some(fences) = self.fences_mut(fp) else { return };
        let Some(f) = fences.iter_mut().find(|f| f.id == id) else { return };
        const GRID: f32 = 10.0;
        const EDGE: f32 = 12.0;
        let h = if f.collapsed { TITLEBAR_H } else { f.size.h as f32 };
        let w = f.size.w as f32;
        let snap = |v: f32| if snap_grid { (v / GRID).round() * GRID } else { v };
        let mut nx = snap(x);
        let mut ny = snap(y);
        if nx < EDGE {
            nx = 0.0;
        }
        if ny < EDGE {
            ny = 0.0;
        }
        if lw - (nx + w) < EDGE {
            nx = lw - w;
        }
        if lh - (ny + h) < EDGE {
            ny = lh - h;
        }
        nx = nx.clamp(0.0, (lw - w).max(0.0));
        ny = ny.clamp(0.0, (lh - h).max(0.0));
        f.anchor = Anchor { x_pct: (nx / lw) as f64, y_pct: (ny / lh) as f64 };
    }

    /// 缩放栅栏（最小尺寸 + 网格吸附 + 屏内钳制）。
    pub fn resize_fence(
        &mut self,
        fp: &str,
        id: &str,
        rect: (f32, f32, f32, f32),
        snap_grid: bool,
    ) {
        let (lw, lh) = self.monitor_size(fp);
        let Some(fences) = self.fences_mut(fp) else { return };
        let Some(f) = fences.iter_mut().find(|f| f.id == id) else { return };
        const GRID: f32 = 10.0;
        let snap = |v: f32| if snap_grid { (v / GRID).round() * GRID } else { v };
        let w = snap(rect.2).max(MIN_W as f32);
        let h = snap(rect.3).max(MIN_H as f32);
        let x = snap(rect.0).clamp(0.0, (lw - w).max(0.0));
        let y = snap(rect.1).clamp(0.0, (lh - h).max(0.0));
        f.anchor = Anchor { x_pct: (x / lw) as f64, y_pct: (y / lh) as f64 };
        f.size = FenceSize { w: w as f64, h: h as f64 };
    }

    /// 新建栅栏（items 从原归属移除后放入）。返回新栅栏 id。
    pub fn create_fence(
        &mut self,
        fp: &str,
        rect: (f32, f32, f32, f32),
        items: Vec<String>,
    ) -> String {
        let (lw, lh) = self.monitor_size(fp);
        let lang = self.lang.clone();
        for fences in self.monitors.values_mut() {
            for f in fences.iter_mut() {
                f.items.retain(|i| !items.contains(i));
            }
        }
        let w = rect.2.max(MIN_W as f32);
        let h = rect.3.max(MIN_H as f32);
        let x = rect.0.clamp(0.0, (lw - w).max(0.0));
        let y = rect.1.clamp(0.0, (lh - h).max(0.0));
        let f = FenceConfig {
            id: uuid::Uuid::new_v4().to_string(),
            title: tr(&lang, "newFence"),
            anchor: Anchor { x_pct: (x / lw) as f64, y_pct: (y / lh) as f64 },
            size: FenceSize { w: w as f64, h: h as f64 },
            collapsed: false,
            items,
            view_mode: crate::config::default_view_mode(),
            dock: None,
            dock_style: None,
            portal_path: None,
            portal_sort: None,
        };
        let id = f.id.clone();
        if let Some(fences) = self.fences_mut(fp) {
            fences.push(f);
        }
        id
    }

    /// v1.2 新建文件夹传送门栏（items 恒空，标题默认=文件夹名）。返回新栏 id。
    pub fn create_portal_fence(
        &mut self,
        fp: &str,
        rect: (f32, f32, f32, f32),
        path: String,
    ) -> String {
        let (lw, lh) = self.monitor_size(fp);
        let title = std::path::Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone());
        let w = rect.2.max(MIN_W as f32);
        let h = rect.3.max(MIN_H as f32);
        let x = rect.0.clamp(0.0, (lw - w).max(0.0));
        let y = rect.1.clamp(0.0, (lh - h).max(0.0));
        let f = FenceConfig {
            id: uuid::Uuid::new_v4().to_string(),
            title,
            anchor: Anchor { x_pct: (x / lw) as f64, y_pct: (y / lh) as f64 },
            size: FenceSize { w: w as f64, h: h as f64 },
            collapsed: false,
            items: Vec::new(),
            view_mode: crate::config::default_view_mode(),
            dock: None,
            dock_style: None,
            portal_path: Some(path),
            portal_sort: None,
        };
        let id = f.id.clone();
        if let Some(fences) = self.fences_mut(fp) {
            fences.push(f);
        }
        id
    }

    /// v1.2 普通栏 → 传送门：原图标回未分组或自由桌面，标题改为文件夹名。
    /// 返回转换前快照（撤销用）；目标栏不存在或已是传送门时返回 None。
    pub fn convert_to_portal(
        &mut self,
        fp: &str,
        id: &str,
        path: String,
    ) -> Option<Vec<FenceConfig>> {
        if self.auto_arrange {
            self.ensure_unassigned();
        }
        let auto_arrange = self.auto_arrange;
        let uid = self.unassigned_id.clone();
        let title = std::path::Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone());
        let fences = self.fences_mut(fp)?;
        let pos = fences.iter().position(|f| f.id == id && f.portal_path.is_none())?;
        // 未分组栏自身不可转换（图标无处可去）
        if Some(&fences[pos].id) == uid.as_ref() {
            return None;
        }
        let snapshot = fences.clone();
        let moved: Vec<String> = std::mem::take(&mut fences[pos].items);
        fences[pos].portal_path = Some(path);
        fences[pos].portal_sort = None;
        fences[pos].title = title;
        if auto_arrange && !moved.is_empty() {
            if let Some(uid) = &uid {
                if let Some(u) = fences.iter_mut().find(|f| &f.id == uid) {
                    u.items.extend(moved);
                }
            }
        }
        Some(snapshot)
    }

    /// v1.2 传送门 → 普通栏（内容不迁移，栏变空由规则对账接管后续新图标）。
    pub fn convert_to_normal(&mut self, fp: &str, id: &str) -> bool {
        let Some(fences) = self.fences_mut(fp) else { return false };
        let Some(f) = fences.iter_mut().find(|f| f.id == id && f.portal_path.is_some()) else {
            return false;
        };
        f.portal_path = None;
        f.portal_sort = None;
        true
    }

    /// v1.2 更换传送门目标文件夹（标题同步为新文件夹名）。
    pub fn set_portal_path(&mut self, fp: &str, id: &str, path: String) -> bool {
        let title = std::path::Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.clone());
        let Some(fences) = self.fences_mut(fp) else { return false };
        let Some(f) = fences.iter_mut().find(|f| f.id == id && f.portal_path.is_some()) else {
            return false;
        };
        f.portal_path = Some(path);
        f.title = title;
        true
    }

    /// v1.2 设置传送门排序方式（"name" 存为 None 保持配置精简）。
    pub fn set_portal_sort(&mut self, fp: &str, id: &str, sort: &str) {
        if let Some(fences) = self.fences_mut(fp) {
            if let Some(f) = fences.iter_mut().find(|f| f.id == id && f.portal_path.is_some()) {
                f.portal_sort = if sort == "name" { None } else { Some(sort.to_string()) };
            }
        }
    }

    /// v1.2 全量传送门清单（watcher 注册/启动加载用）：(fence_id, path, sort)。
    pub fn all_portals(&self) -> Vec<(String, String, String)> {
        self.monitors
            .values()
            .flat_map(|fs| fs.iter())
            .filter_map(|f| {
                let path = f.portal_path.clone()?;
                Some((
                    f.id.clone(),
                    path,
                    f.portal_sort.clone().unwrap_or_else(|| "name".into()),
                ))
            })
            .collect()
    }

    /// 删除栅栏：图标回未分组或自由桌面。返回完整快照（撤销用）。
    pub fn delete_fence(&mut self, fp: &str, id: &str) -> Option<(String, Vec<FenceConfig>)> {
        if self.auto_arrange {
            self.ensure_unassigned();
        }
        let auto_arrange = self.auto_arrange;
        if self.is_unassigned(id) {
            return None;
        }
        let uid = self.unassigned_id.clone();
        let fences = self.fences_mut(fp)?;
        let snapshot = fences.clone();
        let pos = fences.iter().position(|f| f.id == id)?;
        let removed = fences.remove(pos);
        if auto_arrange && !removed.items.is_empty() {
            if let Some(uid) = &uid {
                if let Some(u) = fences.iter_mut().find(|f| &f.id == uid) {
                    u.items.extend(removed.items.clone());
                }
            }
        }
        Some((removed.title, snapshot))
    }

    /// 撤销删除：整组恢复。
    pub fn restore_fences(
        &mut self,
        fp: &str,
        snapshot: Vec<FenceConfig>,
        items: &HashMap<String, DesktopItem>,
    ) {
        if let Some(fences) = self.fences_mut(fp) {
            *fences = snapshot;
        }
        self.retain_live_items(items);
        if self.auto_arrange {
            self.ensure_unassigned();
        }
    }

    pub fn rename_fence(&mut self, fp: &str, id: &str, title: String) {
        if let Some(fences) = self.fences_mut(fp) {
            if let Some(f) = fences.iter_mut().find(|f| f.id == id) {
                f.title = title;
            }
        }
    }

    pub fn toggle_collapse(&mut self, fp: &str, id: &str) {
        if let Some(fences) = self.fences_mut(fp) {
            if let Some(f) = fences.iter_mut().find(|f| f.id == id) {
                f.collapsed = !f.collapsed;
            }
        }
    }

    /// 贴边收纳（v1.1）：设置/清除贴边；贴边时锚点吸附至边缘并钳制另一轴。
    pub fn set_dock(&mut self, fp: &str, id: &str, dock: Option<String>) {
        let (lw, lh) = self.monitor_size(fp);
        let Some(fences) = self.fences_mut(fp) else { return };
        let Some(f) = fences.iter_mut().find(|f| f.id == id) else { return };
        let w = (f.size.w as f32).max(MIN_W as f32);
        let h = if f.collapsed { TITLEBAR_H } else { (f.size.h as f32).max(MIN_H as f32) };
        match dock.as_deref() {
            Some("left") => {
                f.anchor.x_pct = 0.0;
                f.anchor.y_pct = ((f.anchor.y_pct as f32 * lh).clamp(0.0, (lh - h).max(0.0)) / lh) as f64;
            }
            Some("right") => {
                f.anchor.x_pct = (((lw - w).max(0.0)) / lw) as f64;
                f.anchor.y_pct = ((f.anchor.y_pct as f32 * lh).clamp(0.0, (lh - h).max(0.0)) / lh) as f64;
            }
            Some("top") => {
                f.anchor.y_pct = 0.0;
                f.anchor.x_pct = ((f.anchor.x_pct as f32 * lw).clamp(0.0, (lw - w).max(0.0)) / lw) as f64;
            }
            _ => {}
        }
        f.dock = dock;
    }

    pub fn dock_of(&self, fp: &str, id: &str) -> Option<String> {
        self.monitors
            .get(fp)?
            .iter()
            .find(|f| f.id == id)
            .and_then(|f| f.dock.clone())
    }

    /// v1.1.1 单栏收纳方式覆盖（None = 跟随全局）。
    pub fn set_dock_style(&mut self, fp: &str, id: &str, style: Option<String>) {
        if let Some(fences) = self.fences_mut(fp) {
            if let Some(f) = fences.iter_mut().find(|f| f.id == id) {
                f.dock_style = style;
            }
        }
    }

    /// 关闭贴边收纳开关时全部还原。返回是否有变化。
    pub fn undock_all(&mut self) -> bool {
        let mut changed = false;
        for fences in self.monitors.values_mut() {
            for f in fences.iter_mut() {
                if f.dock.is_some() {
                    f.dock = None;
                    changed = true;
                }
            }
        }
        changed
    }

    /// 图标归置：从所有栅栏摘除后插入目标（index 为目标内插入位）。
    pub fn assign_items(
        &mut self,
        fp: &str,
        ids: &[String],
        target: &str,
        index: Option<usize>,
    ) {
        for fences in self.monitors.values_mut() {
            for f in fences.iter_mut() {
                f.items.retain(|i| !ids.contains(i));
            }
        }
        if let Some(fences) = self.fences_mut(fp) {
            if let Some(f) = fences
                .iter_mut()
                .find(|f| f.id == target && f.portal_path.is_none())
            {
                let at = index.unwrap_or(f.items.len()).min(f.items.len());
                for (k, id) in ids.iter().enumerate() {
                    f.items.insert(at + k, id.clone());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MonitorLayout;

    fn item(id: &str) -> DesktopItem {
        DesktopItem {
            id: id.into(), path: id.into(), display_name: id.into(),
            kind: "file".into(), ext: "unknown".into(), is_broken: false,
            ..DesktopItem::default()
        }
    }

    fn fence(id: &str, ids: &[&str]) -> FenceConfig {
        FenceConfig {
            id: id.into(), title: id.into(),
            anchor: Anchor { x_pct: 0.0, y_pct: 0.0 },
            size: FenceSize { w: 320.0, h: 260.0 }, collapsed: false,
            items: ids.iter().map(|id| (*id).into()).collect(), view_mode: "icons".into(),
            dock: None, dock_style: None, portal_path: None, portal_sort: None,
        }
    }

    fn init(items: &HashMap<String, DesktopItem>, primary: Vec<FenceConfig>, secondary: Vec<FenceConfig>) -> Model {
        let mut layout = Layout { unassigned_fence_id: Some("unassigned".into()), ..Layout::default() };
        layout.monitors.insert("primary".into(), MonitorLayout { fences: primary });
        layout.monitors.insert("secondary".into(), MonitorLayout { fences: secondary });
        Model::init(&layout, &["primary".into(), "secondary".into()], "primary", (1920.0, 1080.0), items, &[], "en-US")
    }

    fn valid_default(model: &Model) -> &FenceConfig {
        let uid = model.unassigned_id.as_deref().expect("default id");
        model.monitors[&model.primary_fp].iter().find(|f| f.id == uid && f.portal_path.is_none()).expect("valid normal default fence")
    }

    fn init_disabled(
        items: &HashMap<String, DesktopItem>,
        primary: Vec<FenceConfig>,
        secondary: Vec<FenceConfig>,
        rules: &[Rule],
    ) -> Model {
        let mut layout = Layout::default();
        layout.monitors.insert("primary".into(), MonitorLayout { fences: primary });
        layout.monitors.insert("secondary".into(), MonitorLayout { fences: secondary });
        Model::init_with_auto_arrange(
            &layout, &["primary".into(), "secondary".into()], "primary",
            (1920.0, 1080.0), items, rules, "en-US", false,
        )
    }

    fn unknown_rule() -> Rule {
        Rule {
            id: "rule".into(), name: "rule".into(), exts: vec!["unknown".into()],
            match_folders: false, target_fence: "category".into(), enabled: true,
        }
    }

    #[test]
    fn disabled_startup_keeps_matching_and_unmatched_items_on_free_desktop() {
        let mut folder = item("folder");
        folder.kind = "folder".into();
        folder.ext.clear();
        let items = [item("matching"), folder].into_iter().map(|it| (it.id.clone(), it)).collect();
        let model = init_disabled(&items, vec![], vec![], &[unknown_rule()]);
        assert!(!model.auto_arrange);
        assert!(model.unassigned_id.is_none());
        assert!(model.monitors.values().all(Vec::is_empty));
        assert!(!model.is_assigned("matching"));
        assert!(!model.is_assigned("folder"));
    }

    #[test]
    fn disabled_refresh_and_rule_changes_remove_stale_ids_without_assigning_new_items() {
        let mut items = [item("A"), item("B")].into_iter().map(|it| (it.id.clone(), it)).collect();
        let mut model = init_disabled(&items, vec![fence("manual", &["A"])], vec![], &[]);
        assert!(model.is_assigned("A"));
        assert!(!model.is_assigned("B"));
        items.remove("A");
        items.insert("C".into(), item("C"));
        assert!(model.apply_items_changed(&["A".into()], &items, &[unknown_rule()]));
        assert!(!model.reconcile(&items, &[unknown_rule()]));
        assert!(model.monitors["primary"][0].items.is_empty());
        assert_eq!(model.monitors["primary"].len(), 1);
        assert!(model.unassigned_id.is_none());
        assert!(!model.is_assigned("B") && !model.is_assigned("C"));

        model.auto_arrange = true;
        assert!(model.reconcile(&items, &[unknown_rule()]));
        assert!(model.is_assigned("B") && model.is_assigned("C"));
    }

    #[test]
    fn disabled_startup_preserves_manual_assignments_and_adopts_orphans() {
        let items = [item("A"), item("B"), item("C"), item("free")]
            .into_iter().map(|it| (it.id.clone(), it)).collect();
        let mut portal = fence("portal", &["C"]);
        portal.portal_path = Some("folder".into());
        let mut layout = Layout::default();
        layout.monitors.insert("primary".into(), MonitorLayout { fences: vec![fence("manual", &["missing", "A"]), portal] });
        layout.monitors.insert("offline".into(), MonitorLayout { fences: vec![fence("adopted", &["B"])] });
        let model = Model::init_with_auto_arrange(
            &layout, &["primary".into()], "primary", (1920.0, 1080.0),
            &items, &[unknown_rule()], "en-US", false,
        );
        assert_eq!(model.retire, ["offline"]);
        assert_eq!(model.monitors["primary"].len(), 3);
        assert_eq!(model.monitors["primary"][0].items, ["A"]);
        assert!(model.monitors["primary"][1].items.is_empty());
        assert_eq!(model.monitors["primary"][2].items, ["B"]);
        assert!(model.is_assigned("A") && model.is_assigned("B"));
        assert!(!model.is_assigned("C") && !model.is_assigned("free"));
    }

    #[test]
    fn manual_assignment_and_release_work_without_enabling_auto_arrange() {
        let items = [item("A"), item("B"), item("free")].into_iter().map(|it| (it.id.clone(), it)).collect();
        let mut model = init_disabled(&items, vec![fence("manual", &[])], vec![fence("secondary", &["B"])], &[]);
        model.assign_items("primary", &["A".into()], "manual", None);
        assert_eq!(model.monitors["primary"][0].items, ["A"]);
        assert!(model.is_assigned("A") && model.is_assigned("B"));
        model.release_items(&["A".into(), "B".into(), "missing".into()]);
        assert!(model.monitors.values().flatten().all(|f| f.items.is_empty()));
        assert!(!model.is_assigned("A") && !model.is_assigned("B"));
        assert!(!model.auto_arrange && model.unassigned_id.is_none());
    }

    #[test]
    fn disabled_delete_releases_contents_and_undo_restores_without_default_creation() {
        let items = [item("A"), item("free")].into_iter().map(|it| (it.id.clone(), it)).collect();
        for existing_default in [false, true] {
            let mut fences = vec![fence("manual", &["A"])];
            if existing_default { fences.push(fence("unassigned", &[])); }
            let mut model = init_disabled(&items, fences, vec![], &[]);
            if existing_default { model.unassigned_id = Some("unassigned".into()); }
            let (_, snapshot) = model.delete_fence("primary", "manual").unwrap();
            assert!(!model.is_assigned("A") && !model.is_assigned("free"));
            assert_eq!(model.monitors["primary"].len(), usize::from(existing_default));
            if existing_default { assert!(valid_default(&model).items.is_empty()); }
            model.restore_fences("primary", snapshot, &items);
            assert!(model.is_assigned("A") && !model.is_assigned("free"));
            assert_eq!(model.monitors["primary"].len(), 1 + usize::from(existing_default));
            assert_eq!(model.unassigned_id.is_some(), existing_default);
        }
    }

    #[test]
    fn disabled_portal_conversion_releases_contents_without_default_creation() {
        let items = [item("A"), item("free")].into_iter().map(|it| (it.id.clone(), it)).collect();
        for existing_default in [false, true] {
            let mut fences = vec![fence("manual", &["A"])];
            if existing_default { fences.push(fence("unassigned", &[])); }
            let mut model = init_disabled(&items, fences, vec![], &[]);
            if existing_default { model.unassigned_id = Some("unassigned".into()); }
            let snapshot = model.convert_to_portal("primary", "manual", "folder".into()).unwrap();
            assert_eq!(snapshot[0].items, ["A"]);
            assert!(model.monitors["primary"][0].items.is_empty());
            assert_eq!(model.monitors["primary"][0].portal_path.as_deref(), Some("folder"));
            assert!(!model.is_assigned("A") && !model.is_assigned("free"));
            assert_eq!(model.monitors["primary"].len(), 1 + usize::from(existing_default));
            assert_eq!(model.unassigned_id.is_some(), existing_default);
            if existing_default { assert!(valid_default(&model).items.is_empty()); }
        }
    }

    #[test]
    fn explicit_arrange_runs_once_without_changing_the_disabled_setting() {
        let mut items = [item("A"), item("B")].into_iter().map(|it| (it.id.clone(), it)).collect();
        let mut model = init_disabled(&items, vec![fence("manual", &["A"])], vec![], &[]);
        model.arrange_all(&items, &[]);
        assert!(!model.auto_arrange);
        assert_eq!(valid_default(&model).items, ["A", "B"]);
        assert!(model.monitors["primary"][0].items.is_empty());
        items.insert("C".into(), item("C"));
        assert!(!model.apply_items_changed(&[], &items, &[unknown_rule()]));
        assert!(!model.is_assigned("C"));
        assert_eq!(valid_default(&model).items, ["A", "B"]);
        assert!(!model.auto_arrange);
    }

    #[test]
    fn startup_removes_missing_ids_on_all_monitors_without_reordering_live_items() {
        let items = [item("A"), item("B"), item("C")].into_iter().map(|it| (it.id.clone(), it)).collect();
        let mut portal = fence("portal", &["C"]);
        portal.portal_path = Some("folder".into());
        let model = init(&items, vec![fence("unassigned", &["missing-primary", "A"])],
                         vec![fence("secondary-fence", &["missing-secondary", "B", "C"]), portal]);
        assert_eq!(valid_default(&model).items, ["A"]);
        assert_eq!(model.monitors["secondary"][0].items, ["B", "C"]);
        assert!(model.monitors["secondary"][1].items.is_empty());
    }

    #[test]
    fn empty_and_nonempty_default_fences_cannot_be_deleted_or_converted() {
        for ids in [vec![], vec!["A"]] {
            let items = ids.iter().map(|id| ((*id).to_string(), item(id))).collect();
            let mut model = init(&items, vec![fence("unassigned", &ids)], vec![]);
            let uid = model.unassigned_id.clone().unwrap();
            assert!(model.is_unassigned(&uid));
            assert!(model.delete_fence("primary", &uid).is_none());
            assert!(model.convert_to_portal("primary", &uid, "folder".into()).is_none());
            assert_eq!(valid_default(&model).id, uid);
            assert_eq!(valid_default(&model).items, ids);
        }
    }

    #[test]
    fn rejected_default_deletion_still_accepts_new_unmatched_items_and_arrange() {
        let mut items = HashMap::new();
        let mut model = init(&items, vec![fence("unassigned", &[])], vec![]);
        assert!(model.delete_fence("primary", "unassigned").is_none());
        items.insert("new".into(), item("new"));
        assert!(model.reconcile(&items, &[]));
        model.arrange_all(&items, &[]);
        assert_eq!(valid_default(&model).items, ["new"]);
    }

    #[test]
    fn restore_filters_stale_snapshot_ids_and_repairs_missing_default() {
        let items = [("A".into(), item("A")), ("B".into(), item("B"))].into_iter().collect();
        let mut model = init(&items, vec![fence("unassigned", &["A"])], vec![fence("other", &["B"])]);
        model.monitors.get_mut("secondary").unwrap()[0].items.insert(0, "missing-secondary".into());
        model.restore_fences("primary", vec![fence("restored", &["missing", "A"])], &items);
        assert_eq!(model.monitors["primary"][0].items, ["A"]);
        assert_eq!(model.monitors["secondary"][0].items, ["B"]);
        let uid = valid_default(&model).id.clone();
        assert!(model.delete_fence("primary", &uid).is_none());
    }

    #[test]
    fn missing_or_portal_default_is_repaired_before_rule_reconciliation() {
        for portal_default in [false, true] {
            let mut f = fence("unassigned", &[]);
            if portal_default { f.portal_path = Some("folder".into()); }
            let items = [("A".into(), item("A"))].into_iter().collect();
            let mut model = init(&items, vec![f], vec![]);
            if !portal_default { model.unassigned_id = Some("missing".into()); }
            model.reconcile(&items, &[]);
            assert!(!valid_default(&model).id.is_empty());
            model.arrange_all(&items, &[]);
            assert_eq!(valid_default(&model).items, ["A"]);
        }
    }

    #[test]
    fn ordinary_fence_delete_and_restore_keep_the_default_and_membership() {
        let items = [("A".into(), item("A"))].into_iter().collect();
        let mut model = init(&items, vec![fence("unassigned", &[]), fence("ordinary", &["A"])], vec![]);
        let uid = model.unassigned_id.clone();
        let (_, snapshot) = model.delete_fence("primary", "ordinary").unwrap();
        assert_eq!(valid_default(&model).items, ["A"]);
        model.restore_fences("primary", snapshot, &items);
        assert_eq!(model.unassigned_id, uid);
        assert!(valid_default(&model).items.is_empty());
        assert_eq!(model.monitors["primary"].iter().find(|f| f.id == "ordinary").unwrap().items, ["A"]);
    }
}
