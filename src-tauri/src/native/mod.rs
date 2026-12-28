//! M2 原生栅栏渲染引擎（架构 §11）。
//!
//! T7-2 模型移植与事件接入；T7-3 基础交互；
//! T7-4 栅栏操控（拖动/8 向缩放/管理菜单/删除+撤销 Toast/标题重命名）；
//! T7-5 拖拽体系（图标拖拽排序/跨栏/空白建栏、框选、右键画框、OLE 拖出）。

mod blur;
mod dragdrop;
mod free_desktop;
mod interaction;
mod icon_pipeline;
mod model;
pub mod organization;
mod render;
mod gdi;
mod visibility;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::OnceLock;
use std::time::Instant;

use tauri::{AppHandle, Manager};
use windows::core::w;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TRACKMOUSEEVENT,
    TME_LEAVE, VK_CONTROL, VK_DELETE, VK_ESCAPE, VK_F2, VK_RETURN,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, GetMessageW, GetWindowTextLengthW, GetWindowTextW,
    IsWindow, IsWindowVisible, KillTimer, LoadCursorW, PostMessageW, RegisterClassW, SendMessageW,
    SetForegroundWindow, SetTimer, SetWindowPos, ShowWindow, TrackPopupMenu,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TranslateMessage, WINDOWPOS, WM_APP, WM_KEYDOWN,
    WM_KILLFOCUS,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_RBUTTONUP, WM_SETCURSOR, WM_STYLECHANGING, WM_SYSCOMMAND, WM_TIMER,
    WM_WINDOWPOSCHANGING, WM_SETTINGCHANGE, WNDCLASSW, WS_BORDER, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP, WS_VISIBLE,
    CS_DBLCLKS, GWL_EXSTYLE, HWND_BOTTOM, IDC_ARROW, IDC_SIZENESW,
    IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, MF_SEPARATOR, MF_STRING, MSG, SC_MINIMIZE,
    STYLESTRUCT, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SW_SHOWNOACTIVATE, TPM_LEFTALIGN,
};

use crate::config::{ConfigState, DesktopItem, MonitorInfo, MonitorLayout, Rule, Settings};
use crate::desktop::click_through;
use crate::shell::ShellHandle;
use model::Model;
use render::{Renderer, Surface};
use visibility::{DesktopMode, Visibility};

const REQUIRED_EX: isize = WS_EX_LAYERED.0 as isize | WS_EX_TOOLWINDOW.0 as isize;
const WM_APP_WAKE: u32 = WM_APP + 1;
const TIMER_SAVE: usize = 1;
const TIMER_TOAST: usize = 2;
const TIMER_ANIM: usize = 3;
/// 贴边收纳：peek 期间的光标离开轮询定时器（仅有栏滑出时运行）
const TIMER_DOCK: usize = 4;
/// v1.2 传送门失效恢复探活定时器（仅存在不可用传送门时运行，架构 §13.3）
const TIMER_PORTAL: usize = 5;
const TIMER_DESKTOP: usize = 6;
const TIMER_ICONS: usize = 7;
const TIMER_TOPOLOGY:usize=8;
static DISPLAY_GENERATION:AtomicU64=AtomicU64::new(1);
const FLY_MS: f32 = 240.0;
const COLLAPSE_MS: f32 = 180.0;
/// 贴边收纳滑入/滑出动画时长
const DOCK_MS: f32 = 160.0;
/// 贴边收起后露出的细条宽度（逻辑 px）
const DOCK_STRIP: f32 = 8.0;
/// 光标离开滑出栏多远后收回（迟滞带）
const DOCK_HYST: f32 = 24.0;
/// 拖动松手时光标距屏幕边缘多近判定为贴边收纳
const DOCK_TRIGGER: f32 = 2.0;
const EDIT_SUBCLASS_ID: usize = 0x5A02;
const WM_MOUSELEAVE: u32 = 0x02A3;
const EM_SETSEL: u32 = 0x00B1;
const DRAG_THRESHOLD: f32 = 5.0;

pub struct IconRaw {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}

pub struct SceneStyle {
    pub opacity: f32,
    pub solid: bool,
    pub dark: bool,
    pub preset: String,
}

fn settings_dark(settings: &Settings) -> bool {
    match settings.theme_preset.as_str() {
        "black" | "dark" => true,
        "colorful" | "light" => false,
        _ if settings.theme_mode == "system" => {
            use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
            let mut light = 1u32;
            let mut size = std::mem::size_of::<u32>() as u32;
            unsafe { let _ = RegGetValueW(HKEY_CURRENT_USER, w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None,
                Some((&mut light as *mut u32).cast()), Some(&mut size)); }
            light == 0
        }
        _ => settings.theme_mode == "dark",
    }
}

// ---------- 外部事件 ----------

/// v1.2 文件夹选择框的用途（shell 线程模态选择后经 FolderPicked 回投）。
#[derive(Debug, Clone)]
pub enum PickPurpose {
    /// 栅栏菜单"新建文件夹传送门"：在指定屏 (x,y) 逻辑坐标创建
    NewPortalAt { fp: String, x: f32, y: f32 },
    /// 托盘入口：主屏默认位置创建
    NewPortalDefault,
    /// 普通栏转换为传送门
    Convert { fp: String, fence_id: String },
    /// 传送门更换目标文件夹
    ChangeFolder { fp: String, fence_id: String },
}

pub enum NativeEvent {
    Items {
        #[allow(dead_code)]
        removed: Vec<String>,
        renamed: Vec<(String, String)>,
    },
    IconReady(icon_pipeline::IconCompletion),
    LaunchCompleted { id: String, result: Result<(), String> },
    OrganizationPreview { reply: Sender<Result<organization::OrganizationPlan, String>> },
    OrganizationApply { id: String, excluded: Vec<String>, expires: Instant, reply: Sender<Result<organization::OrganizationOutcome, String>> },
    OrganizationUndo { id: String, expires: Instant, reply: Sender<Result<(), String>> },
    Rules(Vec<Rule>),
    Settings(Settings),
    Arrange,
    /// LL 钩子转发的桌面空白右键画框（phase: 0 start / 1 move / 2 end）
    CreateDrag { label: String, phase: u8, x0: f64, y0: f64, x: f64, y: f64 },
    /// Explorer 原生桌面拖动结束后，只刷新坐标和已归栏图标的裁剪。
    DesktopChanged,
    /// 显示器拓扑变化（WM_DISPLAYCHANGE 去抖后）
    Monitors,
    TopologyReady{generation:u64,result:Result<Vec<crate::config::topology::Screen>,String>},
    /// 全局显隐（托盘/双击桌面）
    ToggleVisibility { restore_icons: bool },
    /// v1.1 检查更新：发现新版本的原生 Toast 提醒
    UpdateToast { msg: String, action: String, url: String },
    /// v1.2 watcher：传送门目标文件夹内容变化
    PortalChanged { fence_id: String },
    /// v1.2 shell：传送门枚举结果（items=None 表示文件夹不可用）
    PortalLoaded {
        fence_id: String,
        epoch: u64,
        items: Option<(Vec<DesktopItem>, usize)>,
    },
    /// v1.2 shell：文件夹选择框结果（path=None 表示取消）
    FolderPicked { purpose: PickPurpose, path: Option<String> },
    /// FIX-024：外部拖拽经过桌面裸露区期间，铺/撤全窗近透明命中帷幕
    /// （ULW 按像素 alpha 命中，空白区 alpha=0 会被 OLE 穿透到 Explorer 桌面）
    ExtDragVeil(bool),
}

static EVENT_TX: OnceLock<Sender<NativeEvent>> = OnceLock::new();
static WAKE_HWND: AtomicIsize = AtomicIsize::new(0);

pub fn notify(ev: NativeEvent) {
    if let Some(tx) = EVENT_TX.get() {
        let _ = tx.send(ev);
        let hwnd = WAKE_HWND.load(Ordering::SeqCst);
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd as *mut _)),
                    WM_APP_WAKE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

pub(crate) fn mark_display_change(){DISPLAY_GENERATION.fetch_add(1,Ordering::SeqCst);}

#[allow(dead_code)]
pub fn is_active() -> bool {
    EVENT_TX.get().is_some()
}

// ---------- 启动 ----------

#[derive(Clone)]
struct WinSpec {
    label: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    scale: f32,
    fingerprint: String,
    screen:crate::config::topology::Screen,
}

impl WinSpec {
    fn monitor_info(&self, primary_fp: &str) -> MonitorInfo {
        MonitorInfo {
            id: self.fingerprint.clone(),
            fingerprint: self.fingerprint.clone(),
            x: self.x,
            y: self.y,
            width: self.w as u32,
            height: self.h as u32,
            scale_factor: self.scale as f64,
            is_primary: self.fingerprint == primary_fp,
        }
    }
}

pub fn start(app: AppHandle) -> Result<(), String> {
    let (specs, primary_fp) = enum_monitor_specs()?;
    let (tx, rx) = channel();
    EVENT_TX.set(tx).map_err(|_| "native already started")?;
    std::thread::Builder::new()
        .name("saura-fence-ui".into())
        .spawn(move || ui_thread(app, specs, primary_fp, rx))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Win32 显示器枚举（不依赖 tauri 主线程，可在 ui 线程重建时调用）。
fn enum_monitor_specs() -> Result<(Vec<WinSpec>, String), String> {
    let screens=crate::desktop::monitors::capture()?;
    let primary=screens.iter().find(|s|s.primary).unwrap().id.clone();
    let specs=screens.into_iter().enumerate().map(|(i,s)|WinSpec {
        label:format!("native-fence-{i}"),x:s.x,y:s.y,
        w:(s.width*s.scale).round() as i32,h:(s.height*s.scale).round() as i32,
        scale:s.scale as f32,fingerprint:s.id.clone(),screen:s,
    }).collect();
    Ok((specs,primary))
}

// ---------- UI 状态 ----------

struct WinCtx {
    hwnd: isize,
    spec: WinSpec,
}

enum RenameTarget {
    Item { fence_id: String, item_id: String },
    Fence(String),
}

impl RenameTarget {
    fn fence_id(&self) -> &str {
        match self {
            Self::Item { fence_id, .. } | Self::Fence(fence_id) => fence_id,
        }
    }
}

struct RenameCtx {
    edit: isize,
    target: RenameTarget,
}

/// Toast 点击动作：撤销删除栅栏 / 打开链接（检查更新）。
enum ToastAction {
    UndoDelete {
        snapshot: Vec<crate::config::FenceConfig>,
        fingerprint: String,
    },
    OpenUrl(String),
}

struct Toast {
    msg: String,
    action_label: String,
    action: ToastAction,
}

#[derive(Default)]
enum Interaction {
    #[default]
    None,
    FencePress { fence: String, off: (f32, f32), start: (f32, f32), moved: bool },
    FenceResize { fence: String, dir: u8, orig: (f32, f32, f32, f32), start: (f32, f32) },
    IconPress { fence: String, item: String, start: (f32, f32), moved: bool },
    IconDrag { fence: String, ids: Vec<String>, pos: (f32, f32), target: Option<String>, last_check: Instant },
    Marquee { fence: String, start: (f32, f32), cur: (f32, f32) },
    CreateDrag { start: (f32, f32), cur: (f32, f32) },
}

enum Hit {
    Resize(String, u8),
    Titlebar(String),
    Item(String, String),
    Body(String),
    ToastUndo,
    Nothing,
}

#[derive(PartialEq, Clone, Copy)]
enum PortalStatus {
    Loading,
    Ready,
    Unavailable,
}

/// v1.2 传送门栏运行态（与桌面快照 Ui.items 隔离，架构 §13.2）。
struct PortalState {
    items: Vec<DesktopItem>,
    /// 截断前总数（>PORTAL_MAX_ITEMS 时标题栏显示角标）
    total: usize,
    status: PortalStatus,
    /// 刷新代际：丢弃更换文件夹/排序后到达的陈旧枚举结果
    epoch: u64,
    /// 在途枚举请求（探活防抖：网络路径 read_dir 可能超过 5s tick 周期，
    /// 未回投前不重复发起，防 shell 线程请求积压）
    in_flight: bool,
}

// 不随栏删除/撤销/转换而复用：同一 fence ID 的旧实例也不能命中新请求（NC-03）。
static NEXT_PORTAL_EPOCH: AtomicU64 = AtomicU64::new(1);

fn next_portal_epoch() -> u64 {
    NEXT_PORTAL_EPOCH.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |epoch| epoch.checked_add(1))
        .expect("portal epoch exhausted")
}

impl PortalState {
    fn new() -> Self {
        Self {
            items: Vec::new(), total: 0, status: PortalStatus::Loading,
            epoch: next_portal_epoch(), in_flight: false,
        }
    }

    /// 切换目录时立即撤掉旧身份，并使尚未返回的枚举失效（NC-03）。
    fn reset_contents(&mut self) {
        self.items.clear();
        self.total = 0;
        self.status = PortalStatus::Loading;
        self.epoch = next_portal_epoch();
        self.in_flight = false;
    }

    fn visible_items(&self) -> &[DesktopItem] {
        if self.status == PortalStatus::Ready { &self.items } else { &[] }
    }

    fn begin_refresh(&mut self) -> u64 {
        self.epoch = next_portal_epoch();
        self.in_flight = true;
        self.epoch
    }

    /// 返回新增身份；陈旧结果不改变当前状态或最新请求的 in_flight。
    fn finish_refresh(
        &mut self,
        epoch: u64,
        items: Option<(Vec<DesktopItem>, usize)>,
    ) -> Option<Vec<String>> {
        if self.epoch != epoch {
            return None;
        }
        self.in_flight = false;
        match items {
            Some((list, total)) => {
                let old_ids: std::collections::HashSet<String> =
                    self.items.iter().map(|it| it.id.clone()).collect();
                let added = list.iter().filter(|it| !old_ids.contains(it.id.as_str()))
                    .map(|it| it.id.clone()).collect();
                self.items = list;
                self.total = total;
                self.status = PortalStatus::Ready;
                Some(added)
            }
            None => {
                self.items.clear();
                self.total = 0;
                self.status = PortalStatus::Unavailable;
                Some(Vec::new())
            }
        }
    }
}

struct Ui {
    app: AppHandle,
    shell: ShellHandle,
    model: Model,
    rules: Vec<Rule>,
    style: SceneStyle,
    snap_grid: bool,
    items: HashMap<String, DesktopItem>,
    desktop: crate::shell::DesktopSnapshot,
    desktop_retries: u8,
    onboarded: bool,
    icons: HashMap<String, IconRaw>,
    icon_pipeline: icon_pipeline::IconPipeline,
    icon_versions: HashMap<String, (String, u32)>,
    icon_touched: HashMap<String, Instant>,
    icon_pending: HashMap<String, (String, u64,u32)>,
    icon_wanted:HashMap<String,(String,u32)>,
    icon_failures: HashMap<String, (Instant, u8)>,
    icon_epoch: u64,
    topology_pending:bool,
    topology_attempts:u8,
    focused: Option<(String, String)>,
    launching: std::collections::HashSet<String>,
    launch_errors: std::collections::HashSet<String>,
    organization: organization::Workspace,
    /// v1.2 传送门内容：fence_id → 状态（items 派生自目标文件夹）
    portal: HashMap<String, PortalState>,
    /// FIX-024：外部拖拽命中帷幕开启中（全窗铺近透明像素供 OLE 命中）
    ext_veil: bool,
    windows: Vec<WinCtx>,
    renderer: Renderer,
    surfaces: HashMap<isize, Surface>,
    hover: Option<(String, Option<String>)>,
    hover_resize: Option<u8>,
    sel_fence: Option<String>,
    selection: Vec<String>,
    scroll: HashMap<String, f32>,
    rename: Option<RenameCtx>,
    interaction: Interaction,
    drag_window: Option<isize>,
    toast: Option<Toast>,
    /// 当前 Toast 定时器挂靠的窗口（替换 Toast 时先杀旧表，审计 v1.1 #3）
    toast_timer_hwnd: Option<isize>,
    events: Receiver<NativeEvent>,
    icon_px: u32,
    icon_logical: f32,
    ext_drop: Option<String>,
    reduced_motion: bool,
    fly_in: HashMap<String, Instant>,
    collapse_anim: HashMap<String, (Instant, f32, f32)>,
    /// fence_id → (背板 hwnd, 上次物理矩形)
    blurs: HashMap<String, (isize, (i32, i32, i32, i32))>,
    visibility: Visibility,
    desktop_enabled: bool,
    /// v1.1 贴边收纳：功能开关（settings.edge_dock）
    edge_dock: bool,
    /// v1.1.1 全局默认收纳方式是否为抽屉式（settings.dock_style == "drawer"）
    dock_drawer_default: bool,
    /// v1.1.1 拖动中触边预反馈：点亮提示带的 (窗口, 边)
    dock_hint: Option<(isize, &'static str)>,
    /// 当前滑出（peek）中的贴边栏
    dock_peek: std::collections::HashSet<String>,
    /// 贴边滑入/滑出动画：fence_id → (t0, from_progress, to_progress)；progress 1=收起 0=滑出
    dock_anim: HashMap<String, (Instant, f32, f32)>,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    UI.with(|cell| {
        let mut borrow = cell.try_borrow_mut().ok()?;
        borrow.as_mut().map(f)
    })
}

fn commit_model(app:&AppHandle,model:&Model)->Result<(),String> {
    let config=app.state::<ConfigState>();
    if !config.settings.lock().desktop_enabled {return Err("Desktop organization is disabled".into());}
    config.update_layout_checked(|candidate|{
        if candidate.topology.active!=model.topology.active {candidate.topology=model.topology.clone();}
        for fp in &model.retire {candidate.monitors.remove(fp);}
        for (fp,fences) in &model.monitors {candidate.monitors.insert(fp.clone(),MonitorLayout{fences:fences.clone()});}
        candidate.unassigned_fence_id=model.unassigned_id.clone();
        if !model.screens.is_empty(){crate::config::topology::capture(candidate,&model.screens)?;}
        Ok(())
    })
}

pub fn preview_organization()->Result<organization::OrganizationPlan,String> {
    if WAKE_HWND.load(Ordering::SeqCst)==0 {return Err("Native desktop is not ready".into());}
    let (reply,rx)=channel();
    EVENT_TX.get().ok_or("Organization workspace needs the native desktop engine")?
        .send(NativeEvent::OrganizationPreview{reply}).map_err(|e|e.to_string())?;
    wake_native();
    rx.recv_timeout(std::time::Duration::from_secs(10)).map_err(|e|e.to_string())?
}
pub fn apply_organization(id:String,excluded:Vec<String>)->Result<organization::OrganizationOutcome,String> {
    if WAKE_HWND.load(Ordering::SeqCst)==0 {return Err("Native desktop is not ready".into());}
    let (reply,rx)=channel();
    EVENT_TX.get().ok_or("Organization workspace needs the native desktop engine")?
        .send(NativeEvent::OrganizationApply{id,excluded,expires:Instant::now()+std::time::Duration::from_secs(8),reply}).map_err(|e|e.to_string())?;
    wake_native();
    rx.recv_timeout(std::time::Duration::from_secs(30)).map_err(|e|e.to_string())?
}
pub fn undo_organization(id:String)->Result<(),String> {
    if WAKE_HWND.load(Ordering::SeqCst)==0 {return Err("Native desktop is not ready".into());}
    let (reply,rx)=channel();
    EVENT_TX.get().ok_or("Organization workspace needs the native desktop engine")?
        .send(NativeEvent::OrganizationUndo{id,expires:Instant::now()+std::time::Duration::from_secs(8),reply}).map_err(|e|e.to_string())?;
    wake_native();
    rx.recv_timeout(std::time::Duration::from_secs(30)).map_err(|e|e.to_string())?
}
fn wake_native() {
    let hwnd=WAKE_HWND.load(Ordering::SeqCst);
    if hwnd!=0 {unsafe {let _=PostMessageW(Some(HWND(hwnd as *mut _)),WM_APP_WAKE,WPARAM(0),LPARAM(0));}}
}

fn ui_thread(
    app: AppHandle,
    specs: Vec<WinSpec>,
    primary_fp: String,
    events: Receiver<NativeEvent>,
) {
    let shell = app.state::<ShellHandle>().inner().clone();
    let config = app.state::<ConfigState>();
    let settings = config.settings.lock().clone();
    let saved_layout = config.layout.lock().clone();
    let screens:Vec<_>=specs.iter().map(|s|s.screen.clone()).collect();
    let layout=match crate::config::topology::transition(&saved_layout,&saved_layout,&[],&screens){
        Ok(layout)=>layout,Err(error)=>{tracing::error!(%error,"display profile preparation failed");return;}
    };
    let rules = config.rules.lock().clone();

    let lang = effective_lang(&settings.language);
    let style = SceneStyle {
        opacity: settings.opacity,
        solid: settings.style == "solid" || settings.theme_preset == "black",
        dark: settings_dark(&settings),
        preset: settings.theme_preset.clone(),
    };

    let extra_virtual: Vec<String> = layout.monitors.values().flat_map(|m| m.fences.iter())
        .filter(|f| f.portal_path.is_none()).flat_map(|f| f.items.iter()).filter(|id| id.starts_with("::{")).cloned().collect();
    let item_list = shell.list_items_with_virtual(settings.manage_system_icons, &extra_virtual);
    let mut items = HashMap::new();
    for it in item_list {
        items.insert(it.id.clone(), it);
    }
    let desktop = if !settings.auto_arrange && settings.onboarded {
        match shell.desktop_snapshot() {
            Ok(snapshot) => {
                free_desktop::merge_items(&mut items, &snapshot);
                snapshot
            }
            Err(error) => { tracing::warn!(%error, "original desktop positions unavailable at startup"); crate::shell::DesktopSnapshot::default() }
        }
    } else { crate::shell::DesktopSnapshot::default() };

    let Some(primary_spec) = specs
        .iter()
        .find(|s| s.fingerprint == primary_fp)
        .or_else(|| specs.first())
    else {
        tracing::error!("no monitor for native engine");
        return;
    };
    let primary_logical = (
        primary_spec.w as f32 / primary_spec.scale,
        primary_spec.h as f32 / primary_spec.scale,
    );
    let icon_logical = icon_size_of(&settings.icon_size);
    let icon_px = (icon_logical * primary_spec.scale).round() as u32;

    let online: Vec<String> = specs.iter().map(|s| s.fingerprint.clone()).collect();
    let mut model = Model::init_with_auto_arrange(
        &layout,
        &online,
        &primary_fp,
        primary_logical,
        &items,
        &rules,
        &lang,
        settings.desktop_enabled && settings.auto_arrange,
    );
    model.set_screens(&screens);
    // v1.1 贴边收纳：开关关闭时启动即还原布局中遗留的 dock 状态（审计 v1.1 #4）
    if !settings.edge_dock {
        model.undock_all();
    }

    // 首次建窗不等待 Shell 图标；后台按实际视口取图。
    let icons = HashMap::new();

    unsafe {
        // RegisterDragDrop 需要 OLE（含 STA COM）
        let _ = windows::Win32::System::Ole::OleInitialize(None);

        let renderer = match Renderer::new() {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(error = %e, "native renderer init failed");
                return;
            }
        };

        let snap_grid = settings.snap_grid;
        let (windows, surfaces) = create_windows(&renderer, specs);
        if let Some(first) = windows.first() {
            WAKE_HWND.store(first.hwnd, Ordering::SeqCst);
        }

        let ui = Ui {
            app,
            shell,
            model,
            rules,
            style,
            snap_grid,
            items,
            desktop,
            desktop_retries: 0,
            onboarded: settings.onboarded,
            icons,
            icon_pipeline: icon_pipeline::IconPipeline::new(),
            icon_versions: HashMap::new(),
            icon_touched: HashMap::new(),
            icon_pending: HashMap::new(),
            icon_wanted:HashMap::new(),
            icon_failures: HashMap::new(),
            icon_epoch: 1,
            topology_pending:false,
            topology_attempts:0,
            focused: None,
            launching: std::collections::HashSet::new(),
            launch_errors: std::collections::HashSet::new(),
            organization: organization::Workspace::default(),
            portal: HashMap::new(),
            ext_veil: false,
            windows,
            renderer,
            surfaces,
            hover: None,
            hover_resize: None,
            sel_fence: None,
            selection: Vec::new(),
            scroll: HashMap::new(),
            rename: None,
            interaction: Interaction::None,
            drag_window: None,
            toast: None,
            toast_timer_hwnd: None,
            events,
            icon_px,
            icon_logical,
            ext_drop: None,
            reduced_motion: settings.reduced_motion,
            fly_in: HashMap::new(),
            collapse_anim: HashMap::new(),
            blurs: HashMap::new(),
            visibility: Visibility::default(),
            desktop_enabled: settings.desktop_enabled,
            edge_dock: settings.edge_dock,
            dock_drawer_default: settings.dock_style == "drawer",
            dock_hint: None,
            dock_peek: std::collections::HashSet::new(),
            dock_anim: HashMap::new(),
        };
        UI.with(|cell| *cell.borrow_mut() = Some(ui));

        with_ui(|ui| {
            ui.refresh_desktop();
            ui.persist(true);
            ui.update_regions();
            ui.setup_all_portals();
            ui.redraw_all();
            if ui.should_show_windows() {
                for w in &ui.windows { let _ = ShowWindow(HWND(w.hwnd as *mut _), SW_SHOWNOACTIVATE); }
            }
            ui.sync_desktop_takeover();
            tracing::info!(windows = ui.windows.len(), "native fence engine ready");
        });

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// 注册窗口类（一次）并创建全部栅栏窗口 + 表面 + 落靶 + 穿透注册。
unsafe fn create_windows(
    renderer: &Renderer,
    specs: Vec<WinSpec>,
) -> (Vec<WinCtx>, HashMap<isize, Surface>) {
    static REGISTER: std::sync::Once = std::sync::Once::new();
    let hinstance = GetModuleHandleW(None).unwrap_or_default();
    let class_name = w!("sAuraNativeFence");
    REGISTER.call_once(|| {
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(fence_wndproc),
            hInstance: hinstance.into(),
            lpszClassName: class_name,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
    let mut windows = Vec::new();
    let mut surfaces = HashMap::new();
    for spec in specs {
        let hwnd = match CreateWindowExW(
            windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(
                REQUIRED_EX as u32 | WS_EX_TRANSPARENT.0,
            ),
            class_name,
            w!("s-Aura"),
            WS_POPUP,
            spec.x,
            spec.y,
            spec.w,
            spec.h,
            None,
            None,
            Some(hinstance.into()),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                tracing::error!(error = %e, "create native fence window failed");
                continue;
            }
        };
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_BOTTOM),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
        click_through::register_window(
            spec.label.clone(),
            hwnd.0 as isize,
            (spec.x, spec.y),
            (spec.w, spec.h),
            spec.scale as f64,
        );
        dragdrop::register(hwnd.0 as isize);
        match renderer.create_surface(spec.w, spec.h, spec.scale) {
            Ok(s) => {
                surfaces.insert(hwnd.0 as isize, s);
            }
            Err(e) => tracing::error!(error = %e, "create surface failed"),
        }
        windows.push(WinCtx { hwnd: hwnd.0 as isize, spec });
    }
    (windows, surfaces)
}

fn effective_lang(setting: &str) -> String {
    if setting == "system" {
        let langid = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        if (langid & 0x3ff) == 0x04 { "zh-CN".into() } else { "en-US".into() }
    } else {
        setting.into()
    }
}

fn dispose_windows(windows:Vec<WinCtx>){for w in windows {dragdrop::revoke(w.hwnd);click_through::remove_native_window(w.hwnd);unsafe{let _=DestroyWindow(HWND(w.hwnd as *mut _));}}}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn icon_size_of(level: &str) -> f32 {
    match level {
        "small" => 32.0,
        "large" => 64.0,
        _ => 48.0,
    }
}

// ---------- Ui 方法 ----------

impl Ui {
    fn desktop_cells(&self, hwnd: isize) -> Vec<free_desktop::Cell> {
        if self.model.auto_arrange || !self.onboarded || !self.desktop_ready() { return Vec::new(); }
        let Some(win) = self.win_by_hwnd(hwnd) else { return Vec::new() };
        let assigned: std::collections::HashSet<&str> = self.model.monitors.values()
            .flat_map(|fences| fences.iter()).filter(|f| f.portal_path.is_none())
            .flat_map(|f| f.items.iter().map(String::as_str)).collect();
        free_desktop::cells(&self.desktop, &self.items, |id| assigned.contains(id),
            (win.spec.x, win.spec.y, win.spec.w, win.spec.h), win.spec.scale)
    }

    fn refresh_desktop(&mut self) {
        if !self.desktop_enabled || self.model.auto_arrange || !self.onboarded { return; }
        match self.shell.desktop_snapshot() {
            Ok(snapshot) => self.desktop = snapshot,
            Err(error) => tracing::warn!(%error, "original desktop positions unavailable"),
        }
        free_desktop::merge_items(&mut self.items, &self.desktop);
        self.fetch_missing_icons();
        if !self.desktop_ready() && self.desktop_retries < 10 {
            self.desktop_retries += 1;
            if let Some(win) = self.windows.first() { unsafe {
                SetTimer(Some(HWND(win.hwnd as *mut _)), TIMER_DESKTOP, 200, None);
            }}
        } else if let Some(win) = self.windows.first() { unsafe {
            let _ = KillTimer(Some(HWND(win.hwnd as *mut _)), TIMER_DESKTOP);
        }}
    }

    fn desktop_ready(&self) -> bool {
        self.desktop.icon_size > 0 && self.items.keys().filter(|id| !self.model.is_assigned(id)).all(|id| {
            free_desktop::position(&self.desktop, id).map(|(x, y)| self.windows.iter().any(|win|
                x >= win.spec.x && x < win.spec.x + win.spec.w && y >= win.spec.y && y < win.spec.y + win.spec.h)).unwrap_or(false)
        })
    }

    fn should_show_windows(&self) -> bool {
        self.desktop_enabled && self.visibility.visible && (self.model.auto_arrange || !self.onboarded || self.desktop_ready())
    }

    fn sync_desktop_takeover(&mut self) {
        if !self.desktop_enabled {
            crate::desktop::icons_layer::show();
        } else if !self.onboarded { return; }
        let show = self.should_show_windows();
        if !show && self.visibility.visible {
            self.interaction = Interaction::None;
            self.selection.clear(); self.sel_fence = None;
            unsafe { let _ = ReleaseCapture(); }
        }
        for win in &self.windows { unsafe {
            let hwnd = HWND(win.hwnd as *mut _);
            if IsWindowVisible(hwnd).as_bool() != show {
                let _ = ShowWindow(hwnd, if show { SW_SHOWNOACTIVATE } else { windows::Win32::UI::WindowsAndMessaging::SW_HIDE });
            }
        }}
        for (blur, _) in self.blurs.values() { blur::set_visible(*blur, show); }
        if !show { self.update_regions(); }
        if !self.desktop_enabled { return; }
        match self.visibility.desktop_mode(self.desktop_enabled, self.onboarded, self.model.auto_arrange, self.desktop_ready()) {
            DesktopMode::Native => {
                let mut holes = Vec::new();
                for win in &self.windows {
                    let cells = free_desktop::cells(&self.desktop, &self.items, |id| !self.model.is_assigned(id),
                        (win.spec.x, win.spec.y, win.spec.w, win.spec.h), win.spec.scale);
                    for cell in cells {
                        holes.push((
                            win.spec.x + (cell.rect.0 * win.spec.scale).floor() as i32,
                            win.spec.y + (cell.rect.1 * win.spec.scale).floor() as i32,
                            win.spec.x + ((cell.rect.0 + cell.rect.2) * win.spec.scale).ceil() as i32,
                            win.spec.y + ((cell.rect.1 + cell.rect.3) * win.spec.scale).ceil() as i32,
                        ));
                    }
                }
                if let Err(error) = crate::desktop::icons_layer::show_native(holes) {
                    tracing::warn!(%error, "original desktop visibility failed");
                    crate::desktop::icons_layer::show();
                }
            }
            DesktopMode::Takeover | DesktopMode::Hidden => {
                if crate::desktop::icons_layer::is_native() || !crate::desktop::icons_layer::is_active() {
                    if let Err(error) = crate::desktop::icons_layer::hide() { tracing::warn!(%error, "desktop takeover failed"); }
                }
            }
            DesktopMode::Original => crate::desktop::icons_layer::show(),
            DesktopMode::Unchanged => {}
        }
    }

    fn win_by_hwnd(&self, hwnd: isize) -> Option<&WinCtx> {
        self.windows.iter().find(|w| w.hwnd == hwnd)
    }

    fn fingerprint_of(&self, hwnd: isize) -> Option<String> {
        self.win_by_hwnd(hwnd).map(|w| w.spec.fingerprint.clone())
    }

    fn desktop_point(&self, hwnd: isize, x: f32, y: f32) -> Option<(isize, f32, f32)> {
        let source = self.win_by_hwnd(hwnd)?;
        let sx = source.spec.x as f32 + x * source.spec.scale;
        let sy = source.spec.y as f32 + y * source.spec.scale;
        let target = self.windows.iter().find(|win| sx >= win.spec.x as f32 && sx < (win.spec.x + win.spec.w) as f32
            && sy >= win.spec.y as f32 && sy < (win.spec.y + win.spec.h) as f32)?;
        Some((target.hwnd, (sx - target.spec.x as f32) / target.spec.scale, (sy - target.spec.y as f32) / target.spec.scale))
    }

    fn display_items<'a>(&'a self, fence: &crate::config::FenceConfig) -> Vec<&'a DesktopItem> {
        interaction::display_items(
            fence,
            &self.items,
            self.portal.get(&fence.id).map(PortalState::visible_items),
        )
    }

    /// 所有文件操作在提交前按来源栏校验，不能仅从全局 ID 表认领旧选区。
    fn selection_items_for(&self, fence_id: Option<&str>, ids: &[String]) -> Vec<&DesktopItem> {
        if fence_id == Some(free_desktop::SOURCE) {
            if !self.visibility.visible || self.model.auto_arrange || !self.onboarded { return Vec::new(); }
            return ids.iter().filter(|id| !self.model.is_assigned(id)
                && free_desktop::position(&self.desktop, id).is_some()).filter_map(|id| self.items.get(id)).collect();
        }
        let fence = fence_id.and_then(|id| self.model.monitors.values()
            .flat_map(|fs| fs.iter()).find(|f| f.id == id));
        let active = self.visibility.visible && fence.map(|f| !self.is_dock_hidden(f)).unwrap_or(false);
        interaction::selection_items(
            fence, fence_id, ids, &self.items,
            fence.and_then(|f| self.portal.get(&f.id)).map(PortalState::visible_items),
            active,
        )
    }

    fn selected_items(&self) -> Vec<&DesktopItem> {
        self.selection_items_for(self.sel_fence.as_deref(), &self.selection)
    }

    fn prune_selection(&mut self) {
        if self.focused.as_ref().is_some_and(|(f,id)|self.selection_items_for(Some(f),std::slice::from_ref(id)).is_empty()) {
            self.focused=None;
        }
        self.selection = self.selected_items().iter().map(|it| it.id.clone()).collect();
        if self.selection.is_empty() {
            self.sel_fence = None;
        }
    }

    /// 结构变化后撤销依附该栏的输入状态，避免旧路径进入后续文件操作。
    fn invalidate_fence_interaction(&mut self, fence_id: &str) {
        if self.focused.as_ref().is_some_and(|(f,_)|f==fence_id) {self.focused=None;}
        interaction::clear_selection_for_fence(fence_id, &mut self.sel_fence, &mut self.selection);
        let cancel = match &self.interaction {
            Interaction::FencePress { fence, .. } | Interaction::FenceResize { fence, .. }
            | Interaction::IconPress { fence, .. } | Interaction::IconDrag { fence, .. }
            | Interaction::Marquee { fence, .. } => fence == fence_id,
            _ => false,
        };
        if cancel {
            self.interaction = Interaction::None;
            self.dock_hint = None;
            unsafe { let _ = ReleaseCapture(); }
            self.update_regions();
        }
        if self.hover.as_ref().map(|(id, _)| id.as_str()) == Some(fence_id) {
            self.hover = None;
            self.hover_resize = None;
        }
        if self.ext_drop.as_deref() == Some(fence_id) {
            self.ext_drop = None;
        }
        if self.rename.as_ref().map(|r| r.target.fence_id()) == Some(fence_id) {
            if let Some(rename) = self.rename.take() {
                unsafe { let _ = DestroyWindow(HWND(rename.edit as *mut _)); }
            }
        }
    }

    /// 与绘制共用动画/收纳后的矩形；框选不能使用动画前的完整内容区域。
    fn display_geometry(&self, fence: &crate::config::FenceConfig) -> (interaction::Rect, bool) {
        let mut rect = self.model.fence_rect(fence);
        let mut collapsed = fence.collapsed;
        if let Some((t0, from, to)) = self.collapse_anim.get(&fence.id) {
            let e = ((Instant::now() - *t0).as_millis() as f32 / COLLAPSE_MS).clamp(0.0, 1.0);
            rect.3 = from + (to - from) * (1.0 - (1.0 - e) * (1.0 - e));
            if e < 1.0 { collapsed = false; }
        }
        if fence.dock.is_some() {
            let p = self.dock_progress(&fence.id);
            rect = self.dock_adjust(fence, rect, p);
            if self.dock_is_drawer(fence) && p >= 0.999 { collapsed = true; }
        }
        (rect, collapsed)
    }

    fn item_viewport(&self, hwnd: isize, rect: interaction::Rect, collapsed: bool) -> Option<interaction::Rect> {
        let win = self.win_by_hwnd(hwnd)?;
        interaction::body_viewport(rect, collapsed, (
            0.0, 0.0, win.spec.w as f32 / win.spec.scale, win.spec.h as f32 / win.spec.scale,
        ))
    }

    /// 外部拖放辅助查询：None 落靶不等于裸桌面（加载中/不可用栏仍占位）。
    fn is_blank_drop_point(&self, hwnd: isize, lx: f32, ly: f32) -> bool {
        self.is_blank_drop_point_excluding(hwnd, lx, ly, &[])
    }

    fn is_blank_drop_point_excluding(&self, hwnd: isize, lx: f32, ly: f32, exclude: &[String]) -> bool {
        let Some(win) = self.win_by_hwnd(hwnd) else { return false };
        if !self.visibility.visible { return false; }
        let mut occupied: Vec<interaction::Rect> = self.model.monitors.get(&win.spec.fingerprint)
            .into_iter().flatten().map(|f| self.display_geometry(f).0).collect();
        if self.toast.is_some() { occupied.push(self.toast_rects(win).0); }
        occupied.extend(free_desktop::drop_areas(self.desktop_cells(hwnd), exclude));
        interaction::is_blank_point((lx, ly), (
            0.0, 0.0, win.spec.w as f32 / win.spec.scale, win.spec.h as f32 / win.spec.scale,
        ), &occupied) && matches!(self.hit_test(hwnd, lx, ly), Hit::Nothing)
    }

    fn toast_rects(&self, win: &WinCtx) -> ((f32, f32, f32, f32), (f32, f32, f32, f32)) {
        let lw = win.spec.w as f32 / win.spec.scale;
        let lh = win.spec.h as f32 / win.spec.scale;
        let rect = (lw - 340.0, lh - 92.0, 320.0, 44.0);
        let undo = (rect.0 + rect.2 - 64.0, rect.1, 56.0, rect.3);
        (rect, undo)
    }

    // ---------- 贴边收纳（v1.1） ----------

    /// 当前收纳进度：1=完全收起（只露细条） 0=完全滑出。
    fn dock_progress(&self, id: &str) -> f32 {
        if let Some((t0, from, to)) = self.dock_anim.get(id) {
            let e = ((Instant::now() - *t0).as_millis() as f32 / DOCK_MS).clamp(0.0, 1.0);
            let e = 1.0 - (1.0 - e) * (1.0 - e); // ease-out
            from + (to - from) * e
        } else if self.dock_peek.contains(id) {
            0.0
        } else {
            1.0
        }
    }

    /// 静止态进度（忽略动画，用于穿透区域：滑出中提前放开区域，收回时立即缩小）。
    fn dock_progress_resting(&self, id: &str) -> f32 {
        if self.dock_peek.contains(id) { 0.0 } else { 1.0 }
    }

    /// 贴边偏移：将栅栏矩形沿所在边推出屏幕，只留 DOCK_STRIP 细条。
    fn dock_shift(
        &self,
        f: &crate::config::FenceConfig,
        rect: (f32, f32, f32, f32),
        progress: f32,
    ) -> (f32, f32) {
        match f.dock.as_deref() {
            Some("left") => (-(rect.2 - DOCK_STRIP) * progress, 0.0),
            Some("right") => ((rect.2 - DOCK_STRIP) * progress, 0.0),
            Some("top") => (0.0, -(rect.3 - DOCK_STRIP) * progress),
            _ => (0.0, 0.0),
        }
    }

    /// v1.1.1 单栏收纳方式（覆盖优先，否则跟随全局设置）。
    fn dock_is_drawer(&self, f: &crate::config::FenceConfig) -> bool {
        f.dock_style
            .as_deref()
            .map(|s| s == "drawer")
            .unwrap_or(self.dock_drawer_default)
    }

    /// 贴边收纳后的可视矩形：QQ 式沿边平移只留细条；抽屉式贴边不动、高度收成标题条。
    fn dock_adjust(
        &self,
        f: &crate::config::FenceConfig,
        rect: (f32, f32, f32, f32),
        progress: f32,
    ) -> (f32, f32, f32, f32) {
        if f.dock.is_none() {
            return rect;
        }
        let mut r = rect;
        if self.dock_is_drawer(f) {
            r.3 = rect.3 - (rect.3 - render::TITLEBAR_H).max(0.0) * progress;
        } else {
            let (dx, dy) = self.dock_shift(f, rect, progress);
            r.0 += dx;
            r.1 += dy;
        }
        r
    }

    /// 贴边栏当前处于收起态（未滑出）。
    fn is_dock_hidden(&self, f: &crate::config::FenceConfig) -> bool {
        f.dock.is_some() && !self.dock_peek.contains(&f.id)
    }

    /// 悬停贴边细条 → 滑出。
    fn open_peek(&mut self, hwnd: isize, id: &str) {
        if self.dock_peek.contains(id) {
            return;
        }
        let from = self.dock_progress(id);
        self.dock_peek.insert(id.to_string());
        if self.reduced_motion {
            self.dock_anim.remove(id);
        } else {
            self.dock_anim
                .insert(id.to_string(), (Instant::now(), from, 0.0));
            self.start_anim_timer(hwnd);
        }
        self.update_regions();
        self.redraw_all();
        self.arm_dock_timer();
    }

    /// 光标离开滑出栏 → 收回。
    fn close_peek(&mut self, hwnd: isize, id: &str) {
        if !self.dock_peek.remove(id) {
            return;
        }
        let from = self.dock_progress(id);
        if self.reduced_motion {
            self.dock_anim.remove(id);
        } else {
            self.dock_anim
                .insert(id.to_string(), (Instant::now(), from, 1.0));
            self.start_anim_timer(hwnd);
        }
        self.update_regions();
        self.redraw_all();
    }

    /// 松手贴边后立即视为滑出态（光标就在栏上），由轮询负责后续收回。
    fn peek_immediately(&mut self, id: &str) {
        self.dock_peek.insert(id.to_string());
        self.dock_anim.remove(id);
        self.arm_dock_timer();
    }

    fn arm_dock_timer(&self) {
        if let Some(first) = self.windows.first() {
            unsafe {
                SetTimer(Some(HWND(first.hwnd as *mut _)), TIMER_DOCK, 150, None);
            }
        }
    }

    /// TIMER_DOCK 轮询：光标离开滑出栏（含迟滞带）即收回。返回是否需要继续轮询。
    fn dock_poll(&mut self) -> bool {
        // 清理已删除/已取消贴边的孤儿 peek 项，避免定时器空转
        {
            let valid: std::collections::HashSet<&String> = self
                .model
                .monitors
                .values()
                .flat_map(|fs| fs.iter().filter(|f| f.dock.is_some()).map(|f| &f.id))
                .collect();
            self.dock_peek.retain(|id| valid.contains(id));
        }
        if self.dock_peek.is_empty() {
            return false;
        }
        // 交互/重命名/菜单期间不收回（拖拽中矩形随时变化，避免误收）
        if !matches!(self.interaction, Interaction::None)
            || self.rename.is_some()
            || self.ext_drop.is_some()
            || MENU_ACTIVE.with(|c| c.get())
        {
            return true;
        }
        let mut pt = windows::Win32::Foundation::POINT::default();
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt);
        }
        let mut to_close: Vec<(isize, String)> = Vec::new();
        for win in &self.windows {
            let Some(fences) = self.model.monitors.get(&win.spec.fingerprint) else {
                continue;
            };
            let lx = (pt.x - win.spec.x) as f32 / win.spec.scale;
            let ly = (pt.y - win.spec.y) as f32 / win.spec.scale;
            for f in fences {
                if f.dock.is_some() && self.dock_peek.contains(&f.id) {
                    let r = self.model.fence_rect(f);
                    let inflated = (
                        r.0 - DOCK_HYST,
                        r.1 - DOCK_HYST,
                        r.2 + DOCK_HYST * 2.0,
                        r.3 + DOCK_HYST * 2.0,
                    );
                    if !point_in(lx, ly, inflated) {
                        to_close.push((win.hwnd, f.id.clone()));
                    }
                }
            }
        }
        for (h, id) in to_close {
            self.close_peek(h, &id);
        }
        !self.dock_peek.is_empty()
    }

    fn redraw(&mut self, hwnd: isize) {
        if !self.desktop_enabled || !self.visibility.visible { return; }
        self.fetch_missing_icons();
        let Some(win) = self.windows.iter().find(|w| w.hwnd == hwnd) else { return };
        let mut fences = self
            .model
            .monitors
            .get(&win.spec.fingerprint)
            .cloned()
            .unwrap_or_default();
        // 贴边栏最后绘制（覆盖在普通栏之上），hit_test 同序镜像
        fences.sort_by_key(|f| f.dock.is_some() as u8);
        let drag_target = match &self.interaction {
            Interaction::IconDrag { target, .. } => target.clone(),
            _ => None,
        };
        // v1.2 传送门占位文案（不可用提示）：先行构建保证生命周期覆盖 FenceDraw
        let overlay_texts: Vec<Option<String>> = fences
            .iter()
            .map(|f| {
                if f.portal_path.is_none() {
                    return None;
                }
                match self.portal.get(&f.id).map(|ps| ps.status) {
                    Some(PortalStatus::Unavailable) => Some(format!(
                        "{}\n{}",
                        model::tr(&self.model.lang, "portalUnavailable"),
                        f.portal_path.as_deref().unwrap_or("")
                    )),
                    _ => None,
                }
            })
            .collect();
        let mut fence_draws = Vec::new();
        let now = Instant::now();
        for (fi, f) in fences.iter().enumerate() {
            let (rect, collapsed) = self.display_geometry(f);
            let grip = if f.dock.is_some() && !self.dock_is_drawer(f) && self.dock_progress(&f.id) >= 0.95 {
                Some(dock_grip_rect(f.dock.as_deref().unwrap_or(""), rect))
            } else {
                None
            };
            let scroll = *self.scroll.get(&f.id).unwrap_or(&0.0);
            let dragging_ids: Option<&Vec<String>> = match &self.interaction {
                Interaction::IconDrag { ids, .. } => Some(ids),
                _ => None,
            };
            // v1.2 传送门：条目来自 portal 状态；普通栏来自桌面快照
            let portal_state = if f.portal_path.is_some() { self.portal.get(&f.id) } else { None };
            macro_rules! mk_item {
                ($it:expr) => {{
                    let it = $it;
                    render::ItemDraw {
                        anim: self
                            .fly_in
                            .get(&it.id)
                            .map(|t0| ((now - *t0).as_millis() as f32 / FLY_MS).clamp(0.0, 1.0))
                            .unwrap_or(1.0),
                        id: &it.id,
                        name: &it.display_name,
                        icon: self.icons.get(&it.id),
                        focused: self.focused.as_ref().is_some_and(|(fid,id)| fid==&f.id && id==&it.id),
                        busy: self.launching.contains(&it.id),
                        error: self.launch_errors.contains(&it.id),
                        kind: &it.kind,
                        ext: &it.ext,
                        size: it.size,
                        modified: it.modified,
                        hovered: self
                            .hover
                            .as_ref()
                            .map(|(fid, iid)| {
                                fid == &f.id && iid.as_deref() == Some(it.id.as_str())
                            })
                            .unwrap_or(false),
                        selected: (self.sel_fence.as_deref() == Some(f.id.as_str())
                            && self.selection.iter().any(|s| s == &it.id))
                            || dragging_ids.map(|d| d.contains(&it.id)).unwrap_or(false),
                    }
                }};
            }
            let items: Vec<render::ItemDraw> = interaction::display_items(
                f, &self.items, portal_state.map(PortalState::visible_items),
            ).into_iter().map(|it| mk_item!(it)).collect();
            let overlay = portal_state.and_then(|ps| match ps.status {
                PortalStatus::Unavailable => overlay_texts[fi].as_deref(),
                _ => None,
            });
            let truncated = portal_state
                .map(|ps| ps.total > crate::config::PORTAL_MAX_ITEMS)
                .unwrap_or(false);
            fence_draws.push(render::FenceDraw {
                rect,
                title: &f.title,
                collapsed,
                tiles: f.view_mode == "tiles",
                details: f.view_mode == "details",
                scroll,
                items,
                highlight: drag_target.as_deref() == Some(f.id.as_str())
                    || self.ext_drop.as_deref() == Some(f.id.as_str()),
                grip,
                portal: f.portal_path.is_some(),
                overlay,
                badge: if truncated { Some("500+") } else { None },
            });
        }
        let marquee = match &self.interaction {
            Interaction::Marquee { fence, start, cur } => {
                fences.iter().find(|f| &f.id == fence).and_then(|f| {
                    let (r, collapsed) = self.display_geometry(f);
                    self.item_viewport(hwnd, r, collapsed).and_then(|viewport| {
                        interaction::intersect((start.0.min(cur.0), start.1.min(cur.1),
                            (cur.0 - start.0).abs(), (cur.1 - start.1).abs()), viewport)
                    })
                })
            }
            Interaction::CreateDrag { start, cur } => Some((
                start.0.min(cur.0), start.1.min(cur.1),
                (cur.0 - start.0).abs(), (cur.1 - start.1).abs(),
            )),
            _ => None,
        };
        let ghost = match &self.interaction {
            Interaction::IconDrag { ids, pos, .. } => Some(render::GhostDraw {
                icon: ids.first().and_then(|id| self.icons.get(id)),
                count: ids.len(),
                pos: self.drag_window.and_then(|source| self.win_by_hwnd(source)).map(|source| (
                    (source.spec.x as f32 + pos.0 * source.spec.scale - win.spec.x as f32) / win.spec.scale,
                    (source.spec.y as f32 + pos.1 * source.spec.scale - win.spec.y as f32) / win.spec.scale,
                )).unwrap_or(*pos),
            }),
            _ => None,
        };
        let (toast_rect, undo_rect) = self.toast_rects(win);
        let toast = self.toast.as_ref().map(|t| render::ToastDraw {
            msg: &t.msg,
            undo: &t.action_label,
            rect: toast_rect,
            undo_rect,
        });
        // v1.1.1 拖动触边预反馈：目标边提示带（仅拖动所在窗口）
        let edge_hint = self.dock_hint.and_then(|(hh, e)| {
            if hh != hwnd {
                return None;
            }
            let lw = win.spec.w as f32 / win.spec.scale;
            let lh = win.spec.h as f32 / win.spec.scale;
            Some(match e {
                "left" => (0.0, 0.0, 6.0, lh),
                "right" => (lw - 6.0, 0.0, 6.0, lh),
                _ => (0.0, 0.0, lw, 6.0),
            })
        });
        let view = render::DrawView {
            win_pos: (win.spec.x, win.spec.y),
            win_size: (win.spec.w, win.spec.h),
            scale: win.spec.scale,
            style: &self.style,
            icon_size: self.icon_logical,
            fences: fence_draws,
            marquee,
            ghost,
            toast,
            edge_hint,
            hit_veil: self.ext_veil,
        };
        if let Some(surface) = self.surfaces.get_mut(&hwnd) {
            if let Err(e) = self.renderer.draw(surface, HWND(hwnd as *mut _), &view) {
                tracing::error!(error = %e, "native draw failed");
            }
        }
        self.sync_blurs(hwnd);
    }

    /// 亚克力背板同步（真毛玻璃）：毛玻璃模式下每栅栏一块，跟随矩形。
    fn sync_blurs(&mut self, hwnd: isize) {
        let acrylic = !self.style.solid && self.should_show_windows();
        let Some(win) = self.windows.iter().find(|w| w.hwnd == hwnd) else { return };
        let scale = win.spec.scale;
        let (wx, wy) = (win.spec.x, win.spec.y);
        let fences = self
            .model
            .monitors
            .get(&win.spec.fingerprint)
            .cloned()
            .unwrap_or_default();
        let now = Instant::now();
        let mut live: std::collections::HashSet<String> = std::collections::HashSet::new();
        if acrylic {
            for f in &fences {
                live.insert(f.id.clone());
                let mut r = self.model.fence_rect(f);
                if let Some((t0, from, to)) = self.collapse_anim.get(&f.id) {
                    let e = ((now - *t0).as_millis() as f32 / COLLAPSE_MS).clamp(0.0, 1.0);
                    let e = 1.0 - (1.0 - e) * (1.0 - e);
                    r.3 = from + (to - from) * e;
                }
                if f.dock.is_some() {
                    let p = self.dock_progress(&f.id);
                    r = self.dock_adjust(f, r, p);
                }
                let phys = (
                    wx + (r.0 * scale) as i32,
                    wy + (r.1 * scale) as i32,
                    (r.2 * scale) as i32,
                    (r.3 * scale) as i32,
                );
                match self.blurs.get(&f.id) {
                    Some((b, last)) if *last == phys => {
                        let _ = b;
                    }
                    Some((b, _)) => {
                        blur::set_pos(*b, hwnd, phys.0, phys.1, phys.2, phys.3);
                        self.blurs.insert(f.id.clone(), (*b, phys));
                    }
                    None => {
                        if let Some(b) =
                            blur::create(hwnd, self.style.dark, self.style.opacity)
                        {
                            blur::set_pos(b, hwnd, phys.0, phys.1, phys.2, phys.3);
                            self.blurs.insert(f.id.clone(), (b, phys));
                        }
                    }
                }
            }
        }
        let stale: Vec<String> = self
            .blurs
            .keys()
            .filter(|id| !live.contains(*id))
            .cloned()
            .collect();
        for id in stale {
            if let Some((b, _)) = self.blurs.remove(&id) {
                blur::destroy(b);
            }
        }
    }

    /// 折叠/展开（带高度动画）。
    fn toggle_collapse_animated(&mut self, fp: &str, fence_id: &str, hwnd: isize) {
        let from = self
            .model
            .monitors
            .get(fp)
            .and_then(|fs| fs.iter().find(|f| f.id == fence_id))
            .map(|f| self.model.fence_rect(f).3);
        self.model.toggle_collapse(fp, fence_id);
        if !self.reduced_motion {
            let to = self
                .model
                .monitors
                .get(fp)
                .and_then(|fs| fs.iter().find(|f| f.id == fence_id))
                .map(|f| self.model.fence_rect(f).3);
            if let (Some(from), Some(to)) = (from, to) {
                self.collapse_anim
                    .insert(fence_id.to_string(), (Instant::now(), from, to));
                self.start_anim_timer(hwnd);
            }
        }
        self.persist(false);
        self.update_regions();
        self.redraw(hwnd);
    }

    /// 显示 Toast：替换旧 Toast 时先杀旧定时器，避免跨窗口交叉抵消（审计 v1.1 #3）。
    fn show_toast(&mut self, toast: Toast, hwnd: isize, ms: u32) {
        self.dismiss_toast_timer();
        self.toast = Some(toast);
        self.toast_timer_hwnd = Some(hwnd);
        unsafe {
            SetTimer(Some(HWND(hwnd as *mut _)), TIMER_TOAST, ms, None);
        }
        self.update_regions();
        self.redraw_all();
    }

    fn dismiss_toast_timer(&mut self) {
        if let Some(h) = self.toast_timer_hwnd.take() {
            unsafe {
                let _ = KillTimer(Some(HWND(h as *mut _)), TIMER_TOAST);
            }
        }
    }

    fn start_anim_timer(&self, hwnd: isize) {
        unsafe {
            SetTimer(Some(HWND(hwnd as *mut _)), TIMER_ANIM, 16, None);
        }
    }

    /// 动画滴答：清理已完成项；全部结束后停表。返回是否仍有动画。
    fn anim_tick(&mut self) -> bool {
        let now = Instant::now();
        self.fly_in
            .retain(|_, t0| (now - *t0).as_millis() as f32 <= FLY_MS);
        self.collapse_anim
            .retain(|_, (t0, _, _)| (now - *t0).as_millis() as f32 <= COLLAPSE_MS);
        self.dock_anim
            .retain(|_, (t0, _, _)| (now - *t0).as_millis() as f32 <= DOCK_MS);
        self.redraw_all();
        !(self.fly_in.is_empty() && self.collapse_anim.is_empty() && self.dock_anim.is_empty())
    }

    fn redraw_all(&mut self) {
        let hwnds: Vec<isize> = self.windows.iter().map(|w| w.hwnd).collect();
        for h in hwnds {
            self.redraw(h);
        }
    }

    fn update_regions(&self) {
        if !self.should_show_windows() {
            let original_icons_visible = self.visibility.desktop_mode(self.desktop_enabled, self.onboarded,
                self.model.auto_arrange, self.desktop_ready()) == DesktopMode::Original;
            for win in &self.windows {
                // 只排除仍可见的原桌面图标；纯净隐藏后旧图标位置也应能双击恢复。
                let cells = if original_icons_visible {
                    free_desktop::cells(&self.desktop, &self.items, |_| false,
                        (win.spec.x, win.spec.y, win.spec.w, win.spec.h), win.spec.scale)
                } else { Vec::new() };
                click_through::update_native_icon_regions(&win.spec.label, cells.into_iter()
                    .map(|cell| click_through::Rect { x: cell.rect.0 as f64, y: cell.rect.1 as f64,
                        w: cell.rect.2 as f64, h: cell.rect.3 as f64 }).collect());
                click_through::update_regions(&win.spec.label, Vec::new());
            }
            return;
        }
        // 交互进行中（拖拽/框选/画框）整窗可交互，避免中途穿透切换；
        // Toast 只放开自身矩形（审计 v1.1 #1：静默更新 Toast 不得劫持整个桌面）
        let full = !matches!(self.interaction, Interaction::None);
        for win in &self.windows {
            // 原版图标只用于排除桌面空白手势，绝不进入软件的交互区域。
            click_through::update_native_icon_regions(&win.spec.label, self.desktop_cells(win.hwnd)
                .into_iter().map(|cell| click_through::Rect { x: cell.rect.0 as f64, y: cell.rect.1 as f64,
                    w: cell.rect.2 as f64, h: cell.rect.3 as f64 }).collect());
            let rects = if full {
                vec![click_through::Rect {
                    x: 0.0,
                    y: 0.0,
                    w: win.spec.w as f64 / win.spec.scale as f64,
                    h: win.spec.h as f64 / win.spec.scale as f64,
                }]
            } else {
                let mut rects: Vec<click_through::Rect> = self
                    .model
                    .monitors
                    .get(&win.spec.fingerprint)
                    .map(|fences| {
                        fences
                            .iter()
                            .map(|f| {
                                let mut r = self.model.fence_rect(f);
                                // 贴边栏：收起时区域只剩露出部分，滑出时放开整栏
                                if f.dock.is_some() {
                                    let p = self.dock_progress_resting(&f.id);
                                    r = self.dock_adjust(f, r, p);
                                }
                                click_through::Rect {
                                    x: r.0 as f64,
                                    y: r.1 as f64,
                                    w: r.2 as f64,
                                    h: r.3 as f64,
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if self.toast.is_some() {
                    let (tr, _) = self.toast_rects(win);
                    rects.push(click_through::Rect {
                        x: tr.0 as f64,
                        y: tr.1 as f64,
                        w: tr.2 as f64,
                        h: tr.3 as f64,
                    });
                }
                rects
            };
            click_through::update_regions(&win.spec.label, rects);
        }
    }

    fn persist(&mut self, immediate: bool) {
        if self.desktop_enabled && !self.model.auto_arrange && self.onboarded {
            self.refresh_desktop();
            self.sync_desktop_takeover();
        }
        if immediate {
            self.do_persist();
        } else if let Some(first) = self.windows.first() {
            unsafe {
                SetTimer(Some(HWND(first.hwnd as *mut _)), TIMER_SAVE, 500, None);
            }
        }
    }

    fn do_persist(&mut self) {
        if let Err(error)=commit_model(&self.app,&self.model) {
            tracing::error!(%error,"persist layout failed");
            let saved=self.app.state::<ConfigState>().layout.lock().clone();
            self.model.monitors=saved.monitors.into_iter().map(|(fp,m)|(fp,m.fences)).collect();
            self.model.unassigned_id=saved.unassigned_fence_id;
            self.model.retire.clear();
            if let Some(win)=self.windows.first().map(|w|w.hwnd) {
                self.show_toast(Toast {msg:model::tr(&self.model.lang,"saveFailed"),action_label:String::new(),action:ToastAction::OpenUrl(String::new())},win,6000);
            }
        } else {self.model.retire.clear();}
    }

    /// 命中测试（含缩放手柄与 Toast）。
    fn hit_test(&self, hwnd: isize, lx: f32, ly: f32) -> Hit {
        if let Some(win) = self.win_by_hwnd(hwnd) {
            if self.toast.is_some() {
                let (tr, ur) = self.toast_rects(win);
                if point_in(lx, ly, ur) {
                    return Hit::ToastUndo;
                }
                if point_in(lx, ly, tr) {
                    return Hit::Nothing;
                }
            }
        }
        let Some(fp) = self.fingerprint_of(hwnd) else { return Hit::Nothing };
        let Some(fences) = self.model.monitors.get(&fp) else { return Hit::Nothing };
        const EDGE: f32 = 6.0;
        // 与 redraw 同序（贴边栏在最上层），倒序命中
        let mut order: Vec<&crate::config::FenceConfig> = fences.iter().collect();
        order.sort_by_key(|f| f.dock.is_some() as u8);
        for f in order.iter().rev() {
            let f = *f;
            let (r, collapsed) = self.display_geometry(f);
            let dock_p = if f.dock.is_some() { self.dock_progress(&f.id) } else { 0.0 };
            let (fx, fy, fw, fh) = r;
            // 缩放手柄带（外扩 4px）；贴边未完全滑出时禁用缩放（细条留给悬停滑出）
            if !collapsed
                && dock_p <= 0.05
                && lx >= fx - 4.0
                && lx <= fx + fw + 4.0
                && ly >= fy - 4.0
                && ly <= fy + fh + 4.0
            {
                let mut dir = 0u8;
                if ly <= fy + EDGE { dir |= 1 } // N
                if ly >= fy + fh - EDGE { dir |= 2 } // S
                if lx <= fx + EDGE { dir |= 4 } // W
                if lx >= fx + fw - EDGE { dir |= 8 } // E
                if dir != 0 && (lx < fx + EDGE || lx > fx + fw - EDGE || ly < fy + EDGE || ly > fy + fh - EDGE)
                {
                    // 标题栏顶边保留给拖动，非角落的 N 边不做缩放
                    if dir == 1 {
                        // fallthrough to titlebar/drag
                    } else {
                        return Hit::Resize(f.id.clone(), dir);
                    }
                }
            }
            if lx < fx || lx > fx + fw || ly < fy || ly > fy + fh {
                continue;
            }
            if ly < fy + render::TITLEBAR_H || collapsed {
                return Hit::Titlebar(f.id.clone());
            }
            let scroll = *self.scroll.get(&f.id).unwrap_or(&0.0);
            let m = render::metrics_for_mode(r.2, self.icon_logical, &f.view_mode);
            if let Some(viewport) = self.item_viewport(hwnd, r, collapsed) {
                if let Some(item) = interaction::hit_item(
                    &self.display_items(f), r, scroll, &m, viewport, (lx, ly),
                ) {
                    return Hit::Item(f.id.clone(), item.id.clone());
                }
            }
            return Hit::Body(f.id.clone());
        }
        Hit::Nothing
    }

    /// 拖拽落点：目标栅栏与插入索引。贴边栏未滑出时不作为落靶。
    /// v1.2：传送门栏不参与内部图标拖拽落靶（语义隔离，架构 §13.4）。
    fn drop_info(&self, hwnd: isize, lx: f32, ly: f32, exclude: &[String]) -> Option<(String, usize)> {
        let fp = self.fingerprint_of(hwnd)?;
        let fences = self.model.monitors.get(&fp)?;
        let mut order: Vec<&crate::config::FenceConfig> = fences.iter().collect();
        order.sort_by_key(|f| f.dock.is_some() as u8);
        for f in order.iter().rev() {
            let f = *f;
            if f.portal_path.is_some() {
                continue;
            }
            if f.dock.is_some() && self.dock_progress(&f.id) > 0.05 {
                continue;
            }
            let r = self.model.fence_rect(f);
            if f.collapsed || lx < r.0 || lx > r.0 + r.2 || ly < r.1 || ly > r.1 + r.3 {
                continue;
            }
            let scroll = *self.scroll.get(&f.id).unwrap_or(&0.0);
            let displayed = self.display_items(f);
            let remaining: Vec<&String> = displayed.iter().map(|it| &it.id)
                .filter(|id| !exclude.contains(*id)).collect();
            let m = render::metrics_for_mode(r.2, self.icon_logical, &f.view_mode);
            let mut index = remaining.len();
            for (visual_idx, _) in remaining.iter().enumerate() {
                let (cx, cy) = render::cell_origin_m(r, visual_idx, scroll, &m);
                if ly >= cy && ly <= cy + m.ch && lx <= cx + m.cw / 2.0 {
                    index = visual_idx;
                    break;
                }
                if ly < cy {
                    index = visual_idx;
                    break;
                }
            }
            return Some((f.id.clone(), index));
        }
        None
    }

    /// v1.2 外部 OLE 拖放落靶：与 drop_info 同序，但传送门栏参与
    /// （落入传送门 = 真实移/复制文件入目标文件夹）。返回 (fence_id, is_portal)。
    fn ext_drop_target(&self, hwnd: isize, lx: f32, ly: f32) -> Option<(String, bool)> {
        let win = self.win_by_hwnd(hwnd)?;
        if !self.visibility.visible || (self.toast.is_some() && point_in(lx, ly, self.toast_rects(win).0)) {
            return None;
        }
        let fences = self.model.monitors.get(&win.spec.fingerprint)?;
        let mut order: Vec<&crate::config::FenceConfig> = fences.iter().collect();
        order.sort_by_key(|f| f.dock.is_some() as u8);
        for f in order.iter().rev() {
            let (r, collapsed) = self.display_geometry(f);
            if !point_in(lx, ly, r) { continue; }
            // 最上层占位拒收时不穿透到后面的栏；调用者另查 is_blank_drop_point。
            if collapsed || (f.dock.is_some() && self.dock_progress(&f.id) > 0.05) {
                return None;
            }
            if f.portal_path.is_some() {
                if self.portal.get(&f.id).map(|ps| ps.status) != Some(PortalStatus::Ready) {
                    return None;
                }
                return Some((f.id.clone(), true));
            }
            return Some((f.id.clone(), false));
        }
        None
    }

    fn fetch_missing_icons(&mut self) {
        // 临时隐藏不是离开可视区；保留有界缓存与请求，恢复时直接复用。
        if !self.visibility.visible { return; }
        let mut needed = Vec::new();
        if self.desktop_enabled {
            for window in &self.windows {
                if let Some(fences) = self.model.monitors.get(&window.spec.fingerprint) {
                    for fence in fences {
                        let (rect, collapsed) = self.display_geometry(fence);
                        if collapsed { continue; }
                        let Some(viewport) = self.item_viewport(window.hwnd,rect,collapsed) else {continue};
                        let metrics = render::metrics_for_mode(rect.2,self.icon_logical,&fence.view_mode);
                        let scroll = *self.scroll.get(&fence.id).unwrap_or(&0.);
                        let first = ((scroll / metrics.ch).floor().max(0.) as usize).saturating_sub(1)*metrics.cols;
                        let count = ((viewport.3 / metrics.ch).ceil() as usize+3)*metrics.cols;
                        needed.extend(self.display_items(fence).into_iter().skip(first).take(count)
                            .map(|item|(item.id.clone(),item.version.clone(),(self.icon_logical*window.spec.scale).round().clamp(16.,256.) as u32)));
                    }
                }
            }
        }
        needed.truncate(icon_pipeline::RAW_ENTRY_LIMIT);
        let mut wanted=HashMap::<String,(String,u32)>::new();
        for (id,version,size) in needed {let entry=wanted.entry(id).or_insert((version,size));entry.1=entry.1.max(size);}
        self.icon_wanted=wanted.clone();
        let keep: std::collections::HashSet<_> = wanted.keys().cloned().collect();
        icon_pipeline::trim_raw(&mut self.icons,&mut self.icon_touched,&keep);
        self.icon_versions.retain(|id,_|self.icons.contains_key(id));
        for surface in self.surfaces.values_mut() { surface.retain_bitmaps(&keep); }
        let now=Instant::now();
        let mut retry_ms = None::<u32>;
        for (id,(version,size)) in wanted {
            if self.icon_versions.get(&id)==Some(&(version.clone(),size)) { self.icon_touched.insert(id,now); continue; }
            if self.icons.remove(&id).is_some() {
                for surface in self.surfaces.values_mut() { Renderer::invalidate_bitmaps(surface,&[id.clone()]); }
            }
            if self.icon_pending.get(&id)==Some(&(version.clone(),self.icon_epoch,size)) { continue; }
            let failure_key=format!("{id}|{version}|{size}");
            if let Some((at, count)) = self.icon_failures.get(&failure_key) {
                let cooldown = std::time::Duration::from_secs(1u64 << count.saturating_sub(1).min(5));
                if let Some(remaining) = cooldown.checked_sub(at.elapsed()) {
                    let wait = remaining.as_millis().clamp(50, u32::MAX as u128) as u32;
                    retry_ms = Some(retry_ms.map(|old| old.min(wait)).unwrap_or(wait));
                    continue;
                }
            }
            if self.icon_pending.len()>=64 {break;}
            if self.icon_pipeline.submit(icon_pipeline::IconRequest {id:id.clone(),version:version.clone(),size,epoch:self.icon_epoch,submitted:now}) {
                self.icon_pending.insert(id,(version,self.icon_epoch,size));
            }
        }
        // 可视图标冷却后自动恢复；重绘本身不能让重试永久失去唤醒。
        if let (Some(wait), Some(win)) = (retry_ms, self.windows.first()) { unsafe {
            SetTimer(Some(HWND(win.hwnd as *mut _)), TIMER_ICONS, wait, None);
        }}
    }

    fn accept_icon(&mut self, completion:icon_pipeline::IconCompletion) {
        let request=completion.request;
        if self.icon_pending.get(&request.id)==Some(&(request.version.clone(),request.epoch,request.size)) {self.icon_pending.remove(&request.id);}
        if request.epoch!=self.icon_epoch || self.icon_wanted.get(&request.id)!=Some(&(request.version.clone(),request.size)) {return;}
        let current = self.items.get(&request.id).or_else(||self.portal.values().flat_map(|p|p.items.iter()).find(|i|i.id==request.id));
        if !current.is_some_and(|item|item.version==request.version) {return;}
        match completion.result {
            Ok(icon)=>{
                if icon.bgra.len()>icon_pipeline::RAW_BYTE_LIMIT {return;}
                let key = format!("{}|{}|{}", request.id, request.version, request.size);
                if self.icon_failures.remove(&key).is_some() {
                    tracing::info!(id=%request.id, "icon extraction recovered");
                }
                self.icon_versions.insert(request.id.clone(),(request.version,request.size));
                self.icon_touched.insert(request.id.clone(),Instant::now());
                for surface in self.surfaces.values_mut() {Renderer::invalidate_bitmaps(surface,&[request.id.clone()]);}
                self.icons.insert(request.id,icon);
                // 隐藏期间也会收到在途结果，仍须遵守 raw 缓存硬预算。
                let keep = self.icon_wanted.keys().cloned().collect();
                icon_pipeline::trim_raw(&mut self.icons, &mut self.icon_touched, &keep);
                self.icon_versions.retain(|id, _| self.icons.contains_key(id));
            }
            Err(error)=>{
                let key=format!("{}|{}|{}",request.id,request.version,request.size);
                let count=self.icon_failures.get(&key).map(|(_,n)|n.saturating_add(1)).unwrap_or(1);
                if count.is_power_of_two() {
                    tracing::warn!(id=%request.id, size=request.size, attempt=count, elapsed_ms=request.submitted.elapsed().as_millis(), %error, "icon extraction deferred");
                }
                if self.icon_failures.len()>=512 {self.icon_failures.clear();}
                self.icon_failures.insert(key,(Instant::now(),count));
                if self.visibility.visible { if let Some(win)=self.windows.first() {unsafe {
                    let wait = (1u32 << count.saturating_sub(1).min(5)) * 1000;
                    SetTimer(Some(HWND(win.hwnd as *mut _)), TIMER_ICONS, wait, None);
                }} }
            }
        }
    }

    fn refresh_items(&mut self, manage_system_icons: bool) {
        let extra_virtual: Vec<String> = self.model.monitors.values().flat_map(|fences| fences.iter())
            .filter(|f| f.portal_path.is_none()).flat_map(|f| f.items.iter()).filter(|id| id.starts_with("::{")).cloned().collect();
        let list = match self.shell.list_items_with_virtual_checked(manage_system_icons,&extra_virtual) {
            Ok(list)=>list, Err(error)=>{tracing::warn!(%error,"retaining desktop after failed snapshot");return;}
        };
        let previous: std::collections::HashSet<String> = self.items.keys().cloned().collect();
        self.items = list.into_iter().map(|i| (i.id.clone(), i)).collect();
        self.desktop_retries = 0;
        self.refresh_desktop();
        let removed: Vec<String> = previous.iter().filter(|id| !self.items.contains_key(*id)).cloned().collect();
        let added: Vec<String> = self.items.keys().filter(|id| !previous.contains(*id)).cloned().collect();
        self.fetch_missing_icons();
        if !self.reduced_motion && !added.is_empty() {
            let now = Instant::now();
            for id in added {
                self.fly_in.insert(id, now);
            }
            if let Some(first) = self.windows.first() {
                let h = first.hwnd;
                self.start_anim_timer(h);
            }
        }
        let rules = self.rules.clone();
        self.model.apply_items_changed(&removed, &self.items, &rules);
        self.prune_selection();
    }

    fn drain_events(&mut self) {
        let mut layout_changed = false;
        let mut redraw_needed = false;
        // 已保存的开关先于排队的 Items/Rules 生效，避免关闭期间旧事件继续归栏。
        let was_desktop_enabled = self.desktop_enabled;
        let saved = self.app.state::<ConfigState>().settings.lock().clone();
        self.desktop_enabled = saved.desktop_enabled;
        self.model.auto_arrange = saved.desktop_enabled && saved.auto_arrange;
        while let Ok(ev) = self.events.try_recv() {
            if !self.desktop_enabled && !matches!(ev, NativeEvent::Settings(_) | NativeEvent::OrganizationPreview{..} | NativeEvent::OrganizationApply{..} | NativeEvent::OrganizationUndo{..} | NativeEvent::IconReady(_) | NativeEvent::LaunchCompleted{..} | NativeEvent::TopologyReady{..}) { continue; }
            // 无变化的显示通知不清除前序事件的布局脏标记，也不触发重绘。
            if matches!(ev, NativeEvent::Monitors) {
                self.topology_attempts=0;self.begin_topology_transition();
                continue;
            }
            redraw_needed = true;
            match ev {
                NativeEvent::Items { renamed, .. } => {
                    for (old,new) in renamed {
                        self.model.replace_item_id(&old,&new);
                        for id in &mut self.selection {if *id==old {*id=new.clone();}}
                        if let Some((_,id))=&mut self.focused {if *id==old {*id=new.clone();}}
                    }
                    let manage = {
                        let config = self.app.state::<ConfigState>();
                        let v = config.settings.lock().manage_system_icons;
                        v
                    };
                    self.refresh_items(manage);
                    layout_changed = true;
                }
                NativeEvent::Rules(r) => {
                    self.rules = r;
                    let rules = self.rules.clone();
                    layout_changed |= self.model.reconcile(&self.items, &rules);
                }
                NativeEvent::Settings(queued) => {
                    let s = self.app.state::<ConfigState>().settings.lock().clone();
                    if queued.auto_arrange != s.auto_arrange {
                        tracing::debug!("stale automatic organization event replaced by saved settings");
                    }
                    self.model.auto_arrange = s.auto_arrange;
                    self.desktop_enabled = s.desktop_enabled;
                    if !s.desktop_enabled {
                        self.interaction = Interaction::None;
                        self.selection.clear(); self.sel_fence = None;
                        self.ext_drop = None; self.ext_veil = false;
                        self.hover = None; self.hover_resize = None;
                        self.dock_hint = None; self.dock_peek.clear(); self.dock_anim.clear();
                        self.fly_in.clear(); self.collapse_anim.clear();
                        if let Some(rename) = self.rename.take() { unsafe { let _ = DestroyWindow(HWND(rename.edit as *mut _)); } }
                        unsafe { let _ = ReleaseCapture(); }
                        self.sync_desktop_takeover();
                        self.update_regions();
                        continue;
                    }
                    if !was_desktop_enabled { self.visibility = Visibility::default(); let _ = self.rebuild(); }
                    self.rules = self.app.state::<ConfigState>().rules.lock().clone();
                    self.onboarded = s.onboarded;
                    self.style = SceneStyle {
                        opacity: s.opacity,
                        solid: s.style == "solid" || s.theme_preset == "black",
                        dark: settings_dark(&s),
                        preset: s.theme_preset.clone(),
                    };
                    for (b, _) in self.blurs.values() {
                        blur::apply_acrylic(*b, self.style.dark, self.style.opacity);
                    }
                    self.snap_grid = s.snap_grid;
                    self.reduced_motion = s.reduced_motion;
                    // v1.1 贴边收纳开关：关闭时全部还原（分支末尾统一置 layout_changed）
                    self.edge_dock = s.edge_dock;
                    self.dock_drawer_default = s.dock_style == "drawer";
                    if !s.edge_dock && self.model.undock_all() {
                        self.dock_peek.clear();
                        self.dock_anim.clear();
                    }
                    self.model.lang = effective_lang(&s.language);
                    let new_icon = icon_size_of(&s.icon_size);
                    if (new_icon - self.icon_logical).abs() > 0.1 {
                        self.icon_logical = new_icon;
                        let scale = self
                            .windows
                            .first()
                            .map(|w| w.spec.scale)
                            .unwrap_or(1.0);
                        self.icon_px = (new_icon * scale).round() as u32;
                        self.icons.clear();
                        self.icon_versions.clear();
                        self.icon_epoch+=1;
                        self.icon_pending.clear();
                        self.icon_failures.clear();
                        for surface in self.surfaces.values_mut() {
                            surface.clear_bitmaps();
                        }
                    }
                    self.refresh_items(s.manage_system_icons);
                    tracing::info!(automatic = s.auto_arrange, original_positions = self.desktop.positions.len(), "desktop organization mode applied");
                    // v1.2 图标档位/主题变化后补取传送门可视区图标
                    let pids: Vec<String> = self.portal.keys().cloned().collect();
                    for pid in pids {
                        self.fetch_portal_icons(&pid);
                    }
                    layout_changed = true;
                }
                NativeEvent::Arrange => {
                    let rules = self.rules.clone();
                    self.model.arrange_all(&self.items, &rules);
                    layout_changed = true;
                }
                NativeEvent::IconReady(completion)=>self.accept_icon(completion),
                NativeEvent::LaunchCompleted{id,result}=>{
                    self.launching.remove(&id);
                    if let Err(error)=result {self.launch_errors.insert(id);tracing::warn!(%error,"launch failed");
                        if let Some(win)=self.windows.first().map(|w|w.hwnd) {self.show_toast(Toast{msg:model::tr(&self.model.lang,"launchFailed"),action_label:String::new(),action:ToastAction::OpenUrl(String::new())},win,6000);}
                    }
                }
                NativeEvent::OrganizationPreview{reply}=>{
                    let result=if self.desktop_enabled {Ok(self.organization.preview(&self.model,&self.items,&self.rules))}else{Err("Desktop organization is disabled".into())};
                    let _=reply.send(result);
                }
                NativeEvent::OrganizationApply{id,excluded,expires,reply}=>{
                    let result=if Instant::now()>expires {Err("Organization request expired; refresh preview".into())}else{
                        let app=self.app.clone();
                        self.organization.apply(&id,&excluded,&mut self.model,&self.items,&self.rules,|candidate|commit_model(&app,candidate))
                    };
                    if result.is_ok() {self.model.retire.clear();self.selection.clear();self.focused=None;}
                    let _=reply.send(result);
                }
                NativeEvent::OrganizationUndo{id,expires,reply}=>{
                    let result=if Instant::now()>expires {Err("Organization request expired".into())}else{
                        let app=self.app.clone();self.organization.undo(&id,&mut self.model,&self.items,&self.rules,|candidate|commit_model(&app,candidate))
                    };
                    if result.is_ok() {self.model.retire.clear();self.selection.clear();self.focused=None;}
                    let _=reply.send(result);
                }
                NativeEvent::Monitors => {
                    unreachable!("monitor event handled before dispatch");
                }
                NativeEvent::TopologyReady{generation,result}=>{
                    self.topology_pending=false;
                    if !self.desktop_enabled{continue;}
                    if generation!=DISPLAY_GENERATION.load(Ordering::SeqCst){self.begin_topology_transition();continue;}
                    let result=result.and_then(|screens|self.rebuild_screens(screens,generation));
                    match result {
                        Ok(changed)=>{if changed {layout_changed=false;}self.topology_attempts=0;}
                        Err(error)=>{tracing::warn!(%error,generation,"keeping previous display windows");
                            self.topology_attempts+=1;if self.topology_attempts<3{if let Some(first)=self.windows.first(){unsafe{SetTimer(Some(HWND(first.hwnd as *mut _)),TIMER_TOPOLOGY,800,None);}}}
                        }
                    }
                }
                NativeEvent::ToggleVisibility { restore_icons } => {
                    self.visibility.toggle(restore_icons);
                    tracing::info!(visible = self.visibility.visible, restore_icons, "desktop visibility toggled");
                    self.update_regions();
                }
                NativeEvent::UpdateToast { msg, action, url } => {
                    // v1.1 检查更新：桌面 Toast 提醒（点击"查看"打开下载页）。
                    // 撤销删除 Toast 展示中不抢占（快照优先，审计 v1.1 #3）
                    let undo_active = matches!(
                        &self.toast,
                        Some(Toast { action: ToastAction::UndoDelete { .. }, .. })
                    );
                    if !undo_active {
                        if let Some(first) = self.windows.first().map(|w| w.hwnd) {
                            self.show_toast(
                                Toast {
                                    msg,
                                    action_label: action,
                                    action: ToastAction::OpenUrl(url),
                                },
                                first,
                                8000,
                            );
                        }
                    }
                }
                NativeEvent::DesktopChanged => {
                    if !self.desktop_enabled || self.model.auto_arrange || !self.onboarded { continue; }
                    self.desktop_retries = 0;
                    // 松手仍在 Explorer 消息队列中；稍后读取最终位置，不抢焦点或选区。
                    if let Some(win) = self.windows.first() { unsafe {
                        SetTimer(Some(HWND(win.hwnd as *mut _)), TIMER_DESKTOP, 200, None);
                    }}
                }
                NativeEvent::CreateDrag { label, phase, x0, y0, x, y } => {
                    let hwnd = self
                        .windows
                        .iter()
                        .find(|w| w.spec.label == label)
                        .map(|w| w.hwnd);
                    if let Some(hwnd) = hwnd {
                        match phase {
                            0 | 1 => {
                                self.interaction = Interaction::CreateDrag {
                                    start: (x0 as f32, y0 as f32),
                                    cur: (x as f32, y as f32),
                                };
                                self.redraw(hwnd);
                            }
                            _ => {
                                self.interaction = Interaction::None;
                                let (sx, sy) = (x0 as f32, y0 as f32);
                                let (ex, ey) = (x as f32, y as f32);
                                let (rx, ry) = (sx.min(ex), sy.min(ey));
                                let (rw, rh) = ((ex - sx).abs(), (ey - sy).abs());
                                let rect = if rw >= 40.0 && rh >= 40.0 {
                                    (rx, ry, rw.max(160.0), rh.max(120.0))
                                } else {
                                    (rx, ry, 320.0, 260.0)
                                };
                                if let Some(fp) = self.fingerprint_of(hwnd) {
                                    let id = self.model.create_fence(&fp, rect, Vec::new());
                                    layout_changed = true;
                                    self.redraw(hwnd);
                                    begin_fence_rename_deferred(hwnd, id);
                                }
                            }
                        }
                    }
                }
                NativeEvent::ExtDragVeil(on) => {
                    if self.ext_veil != on {
                        self.ext_veil = on;
                        // drain 末尾的 redraw_all 统一重绘（铺/撤帷幕）
                    }
                }
                NativeEvent::PortalChanged { fence_id } => {
                    self.request_portal_refresh(&fence_id);
                }
                NativeEvent::PortalLoaded { fence_id, epoch, items } => {
                    self.on_portal_loaded(&fence_id, epoch, items);
                }
                NativeEvent::FolderPicked { purpose, path } => {
                    let Some(path) = path else { continue };
                    match purpose {
                        PickPurpose::NewPortalAt { fp, x, y } => {
                            let id = self.model.create_portal_fence(&fp, (x, y, 320.0, 260.0), path);
                            self.setup_portal(&id);
                            layout_changed = true;
                        }
                        PickPurpose::NewPortalDefault => {
                            let fp = self.model.primary_fp.clone();
                            let (lw, lh) = self.model.primary_logical;
                            let id = self.model.create_portal_fence(
                                &fp,
                                (lw * 0.35, lh * 0.3, 320.0, 260.0),
                                path,
                            );
                            self.setup_portal(&id);
                            layout_changed = true;
                        }
                        PickPurpose::Convert { fp, fence_id } => {
                            if let Some(snapshot) = self.model.convert_to_portal(&fp, &fence_id, path) {
                                self.scroll.remove(&fence_id);
                                self.setup_portal(&fence_id);
                                let lang = self.model.lang.clone();
                                if let Some(first) = self.windows.first().map(|w| w.hwnd) {
                                    self.show_toast(
                                        Toast {
                                            msg: model::tr(&lang, "portalConverted"),
                                            action_label: model::tr(&lang, "undo"),
                                            action: ToastAction::UndoDelete {
                                                snapshot,
                                                fingerprint: fp.clone(),
                                            },
                                        },
                                        first,
                                        5000,
                                    );
                                }
                                layout_changed = true;
                            }
                        }
                        PickPurpose::ChangeFolder { fp, fence_id } => {
                            if self.model.set_portal_path(&fp, &fence_id, path) {
                                self.scroll.remove(&fence_id);
                                self.setup_portal(&fence_id);
                                layout_changed = true;
                            }
                        }
                    }
                }
            }
        }
        if layout_changed {
            self.persist(false);
            self.update_regions();
        }
        self.prune_selection();
        if redraw_needed {
            self.redraw_all();
            self.sync_desktop_takeover();
        }
    }

    fn rebuild(&mut self)->bool {self.begin_topology_transition();false}

    fn begin_topology_transition(&mut self) {
        if self.topology_pending{return;}
        self.topology_pending=true;
        let generation=DISPLAY_GENERATION.load(Ordering::SeqCst);
        std::thread::spawn(move||{
            let result=(||{
                let mut last=None;
                for _ in 0..12 {
                    if DISPLAY_GENERATION.load(Ordering::SeqCst)!=generation{return Err("Display generation changed".into());}
                    let current=crate::desktop::monitors::capture()?;
                    if last.as_ref()==Some(&current){return Ok(current);}
                    last=Some(current);std::thread::sleep(std::time::Duration::from_millis(200));
                }
                Err("Display topology did not settle".into())
            })();
            notify(NativeEvent::TopologyReady{generation,result});
        });
    }

    fn rebuild_screens(&mut self,screens:Vec<crate::config::topology::Screen>,generation:u64)->Result<bool,String> {
        if generation!=DISPLAY_GENERATION.load(Ordering::SeqCst){return Err("Stale display generation".into());}
        if self.model.screens==screens && self.windows.iter().all(|w|unsafe{IsWindow(Some(HWND(w.hwnd as *mut _))).as_bool()}&&self.surfaces.contains_key(&w.hwnd)){return Ok(false);}
        let saved=self.app.state::<ConfigState>().layout.lock().clone();
        let live=organization::layout(&self.model);
        let mut candidate=crate::config::topology::transition(&saved,&live,&self.model.screens,&screens)?;
        let primary=screens.iter().find(|s|s.primary).ok_or("Primary display missing")?;
        let online=screens.iter().map(|s|s.id.clone()).collect::<Vec<_>>();
        let mut model=Model::init_with_auto_arrange(&candidate,&online,&primary.id,(primary.width as f32,primary.height as f32),
            &self.items,&self.rules,&self.model.lang,self.model.auto_arrange);
        model.set_screens(&screens);if !self.edge_dock{model.undock_all();}
        let specs=screens.iter().enumerate().map(|(i,s)|WinSpec{label:format!("native-fence-{generation}-{i}"),x:s.x,y:s.y,
            w:(s.width*s.scale).round() as i32,h:(s.height*s.scale).round() as i32,scale:s.scale as f32,
            fingerprint:s.id.clone(),screen:s.clone()}).collect();
        let (windows,surfaces)=unsafe{create_windows(&self.renderer,specs)};
        let prepared=(||{
            if windows.len()!=screens.len() || surfaces.len()!=screens.len(){return Err("Display windows could not all be prepared".into());}
            if generation!=DISPLAY_GENERATION.load(Ordering::SeqCst)||crate::desktop::monitors::capture()?!=screens{return Err("Display topology changed while preparing windows".into());}
            candidate.monitors=model.monitors.iter().map(|(id,fences)|(id.clone(),MonitorLayout{fences:fences.clone()})).collect();
            candidate.unassigned_fence_id=model.unassigned_id.clone();
            crate::config::topology::capture(&mut candidate,&screens)?;
            self.app.state::<ConfigState>().save_layout(candidate.clone())?;
            Ok(())
        })();
        if let Err(error)=prepared{dispose_windows(windows);drop(surfaces);return Err(error);}
        model.topology=candidate.topology;
        if let Some(rename)=self.rename.take(){unsafe{let _=DestroyWindow(HWND(rename.edit as *mut _));}}
        self.dismiss_toast_timer();self.toast=None;self.interaction=Interaction::None;
        self.dock_peek.clear();self.dock_anim.clear();self.dock_hint=None;
        let old=std::mem::replace(&mut self.windows,windows);self.surfaces=surfaces;self.model=model;
        self.organization=organization::Workspace::default();
        if let Some(first)=self.windows.first(){WAKE_HWND.store(first.hwnd,Ordering::SeqCst);}
        dispose_windows(old);
        for (b,_) in self.blurs.values(){blur::destroy(*b);}self.blurs.clear();
        self.icon_epoch+=1;self.icon_pending.clear();self.icon_failures.clear();self.icons.clear();self.icon_versions.clear();
        let scale=self.windows.iter().find(|w|w.spec.fingerprint==self.model.primary_fp).map(|w|w.spec.scale).unwrap_or(1.);
        self.icon_px=(self.icon_logical*scale).round() as u32;
        self.desktop_retries=0;self.refresh_desktop();self.prune_selection();self.update_regions();self.setup_all_portals();self.redraw_all();
        self.sync_desktop_takeover();
        tracing::info!(windows=self.windows.len(),generation,"display topology committed");Ok(true)
    }

    fn move_focus(&mut self,hwnd:isize,key:u16) {
        let Some(fp)=self.fingerprint_of(hwnd) else{return};
        let Some(fences)=self.model.monitors.get(&fp) else{return};
        let active_id=self.focused.as_ref().map(|(f,_)|f.as_str()).or(self.sel_fence.as_deref());
        let eligible:Vec<_>=fences.iter().filter(|f|!f.collapsed&&!self.display_items(f).is_empty()).collect();
        let target=if key==0x09 {let next=eligible.iter().position(|f|Some(f.id.as_str())==active_id).map(|n|(n+1)%eligible.len()).unwrap_or(0);eligible.get(next).copied()}
            else{eligible.iter().find(|f|Some(f.id.as_str())==active_id).copied().or_else(||eligible.first().copied())};
        let Some(fence)=target else{return};
        let rect=self.display_geometry(fence).0;
        let metrics=render::metrics_for_mode(rect.2,self.icon_logical,&fence.view_mode);
        let delta=match key{0x25=>-1,0x27=>1,0x26=>-(metrics.cols as isize),0x28=>metrics.cols as isize,_=>0};
        let current=if key==0x09{None}else{self.focused.as_ref().map(|(_,id)|id.as_str())};
        let items=self.display_items(fence);
        let Some(id)=interaction::focus_target(&items,current,delta) else{return};
        let index=items.iter().position(|item|item.id==id).unwrap_or(0);
        let row=(index/metrics.cols) as f32*metrics.ch;
        let scroll=*self.scroll.get(&fence.id).unwrap_or(&0.);
        let height=(rect.3-render::TITLEBAR_H-render::PAD*2.).max(metrics.ch);
        let next=if row<scroll{row}else if row+metrics.ch>scroll+height{row+metrics.ch-height}else{scroll};
        self.scroll.insert(fence.id.clone(),next);
        self.focused=Some((fence.id.clone(),id.clone()));
        if unsafe{GetKeyState(VK_CONTROL.0 as i32)}>=0 {self.sel_fence=Some(fence.id.clone());self.selection=vec![id];}
        self.redraw(hwnd);
    }

    fn launch(&mut self, id: &str) {
        if !self.launching.insert(id.to_string()) {return;}
        self.launch_errors.remove(id);
        let id=id.to_string();let shell=self.shell.clone();
        std::thread::spawn(move||{let result=shell.launch(id.clone());notify(NativeEvent::LaunchCompleted{id,result});});
        self.redraw_all();
    }

    fn delete_selection(&mut self) {
        self.prune_selection();
        let ids: Vec<String> = self.selected_items().into_iter()
            .filter(|it| it.kind != "virtual").map(|it| it.id.clone()).collect();
        if ids.is_empty() { return; }
        if let Err(e) = self.shell.delete(ids) {
            tracing::warn!(error = %e, "delete failed");
        }
        self.selection.clear();
    }

    /// Ctrl+C：仅提交仍属于当前有效栏的非虚拟项。
    fn copy_selection_to_clipboard(&self) {
        let ids: Vec<String> = self.selected_items().into_iter()
            .filter(|it| it.kind != "virtual").map(|it| it.id.clone()).collect();
        if ids.is_empty() { return; }
        tracing::info!(count = ids.len(), "ctrl+c copy");
        self.shell.copy_clipboard(ids);
    }

    // ---------- 文件夹传送门（v1.2，架构 §13） ----------

    /// 条目查询：桌面快照优先，其次各传送门状态（选中/删除/重命名共用）。
    fn item_by_id(&self, id: &str) -> Option<&DesktopItem> {
        if let Some(it) = self.items.get(id) {
            return Some(it);
        }
        self.portal
            .values()
            .find_map(|ps| ps.visible_items().iter().find(|i| i.id == id))
    }

    /// id 是否为传送门条目（不在桌面快照中）。
    fn is_portal_item(&self, id: &str) -> bool {
        !self.items.contains_key(id) && self.item_by_id(id).is_some()
    }

    /// 传送门栏定位：fence_id → (fingerprint, path, sort)。
    fn portal_lookup(&self, fence_id: &str) -> Option<(String, String, String)> {
        for (fp, fences) in &self.model.monitors {
            if let Some(f) = fences.iter().find(|f| f.id == fence_id) {
                let path = f.portal_path.clone()?;
                let sort = f.portal_sort.clone().unwrap_or_else(|| "name".into());
                return Some((fp.clone(), path, sort));
            }
        }
        None
    }

    /// 注册监听并发起首次枚举（创建/转换/启动加载/重建后调用，可重入）。
    fn setup_portal(&mut self, fence_id: &str) {
        let Some((_fp, path, _sort)) = self.portal_lookup(fence_id) else { return };
        self.invalidate_fence_interaction(fence_id);
        self.portal.entry(fence_id.to_string()).or_insert_with(PortalState::new).reset_contents();
        crate::watcher::portal_watch(fence_id, &path);
        self.request_portal_refresh(fence_id);
    }

    /// 启动/重建后全量注册（幂等）。
    fn setup_all_portals(&mut self) {
        let ids: Vec<String> = self.model.all_portals().into_iter().map(|(id, _, _)| id).collect();
        for id in ids {
            self.setup_portal(&id);
        }
    }

    /// 注销监听并清除运行态（删除栏/转回普通栏时调用），
    /// 连带清理该栏专属的图标缓存与 D2D 位图（防内容高频更换缓慢泄漏）。
    fn teardown_portal(&mut self, fence_id: &str) {
        self.invalidate_fence_interaction(fence_id);
        crate::watcher::portal_unwatch(fence_id);
        if let Some(ps) = self.portal.remove(fence_id) {
            let dead: Vec<String> = ps
                .items
                .iter()
                .filter(|i| !self.items.contains_key(&i.id))
                .map(|i| i.id.clone())
                .collect();
            for id in &dead {
                self.icons.remove(id);
            }
            for surface in self.surfaces.values_mut() {
                Renderer::invalidate_bitmaps(surface, &dead);
            }
        }
        self.scroll.remove(fence_id);
    }

    /// 发起异步重枚举（epoch 递增丢弃陈旧结果）。栏已非传送门时自愈注销。
    fn request_portal_refresh(&mut self, fence_id: &str) {
        let Some((_fp, path, sort)) = self.portal_lookup(fence_id) else {
            // 陈旧监听（栏已删除/已转回普通栏）：自愈注销
            self.teardown_portal(fence_id);
            return;
        };
        let epoch = self.portal.entry(fence_id.to_string())
            .or_insert_with(PortalState::new).begin_refresh();
        self.shell
            .portal_items_async(fence_id.to_string(), epoch, path, sort);
    }

    /// 枚举结果到达：代际校验 → 更新状态、飞入动画、可视区图标。
    fn on_portal_loaded(
        &mut self,
        fence_id: &str,
        epoch: u64,
        items: Option<(Vec<DesktopItem>, usize)>,
    ) {
        let Some(st) = self.portal.get_mut(fence_id) else { return };
        let was_ready = st.status == PortalStatus::Ready;
        let Some(added) = st.finish_refresh(epoch, items) else { return };
        if st.status == PortalStatus::Ready {
            // 从 Loading/Unavailable 恢复时重挂监听，Ready 刷新保留原有飞入行为。
            if !was_ready {
                if let Some((_fp, path, _sort)) = self.portal_lookup(fence_id) {
                    crate::watcher::portal_watch(fence_id, &path);
                }
            }
            if was_ready && !self.reduced_motion && !added.is_empty() {
                let now = Instant::now();
                for id in added { self.fly_in.insert(id, now); }
                if let Some(first) = self.windows.first() { self.start_anim_timer(first.hwnd); }
            }
            self.fetch_portal_icons(fence_id);
        } else {
            self.invalidate_fence_interaction(fence_id);
            crate::watcher::portal_unwatch(fence_id);
            self.arm_portal_timer();
        }
        self.prune_selection();
        self.redraw_all();
    }

    /// 可视区图标懒取（含前后各一屏预取），避免大文件夹全量同步取图。
    fn fetch_portal_icons(&mut self, fence_id: &str) {
        self.fetch_missing_icons();
        let _=fence_id;
    }

    fn arm_portal_timer(&self) {
        if let Some(first) = self.windows.first() {
            unsafe {
                SetTimer(Some(HWND(first.hwnd as *mut _)), TIMER_PORTAL, 5000, None);
            }
        }
    }

    /// TIMER_PORTAL 探活：对不可用传送门发起异步重枚举（read_dir 在 shell 线程
    /// 执行，成败即判活——UI 线程零磁盘 IO，审计 v1.2 P1-2）；成功加载时
    /// on_portal_loaded 恢复 Ready 并重挂监听。返回是否仍需继续轮询。
    fn portal_rescue_poll(&mut self) -> bool {
        let unavailable: Vec<String> = self
            .portal
            .iter()
            .filter(|(_, st)| st.status == PortalStatus::Unavailable && !st.in_flight)
            .map(|(id, _)| id.clone())
            .collect();
        for fence_id in &unavailable {
            if self.portal_lookup(fence_id).is_some() {
                self.request_portal_refresh(fence_id);
            } else {
                self.teardown_portal(fence_id);
            }
        }
        self.portal
            .values()
            .any(|st| st.status == PortalStatus::Unavailable)
    }
}

fn point_in(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

/// 贴边收起后细条上的抓手指示条（视觉提示）。
fn dock_grip_rect(edge: &str, r: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    match edge {
        "left" | "right" => {
            let len = (r.3 * 0.35).clamp(24.0, 64.0).min((r.3 - 8.0).max(8.0));
            let x0 = if edge == "left" { r.0 + r.2 - DOCK_STRIP } else { r.0 };
            (
                x0 + (DOCK_STRIP - 3.0) / 2.0,
                r.1 + (r.3 - len) / 2.0,
                3.0,
                len,
            )
        }
        _ => {
            let len = (r.2 * 0.35).clamp(24.0, 64.0).min((r.2 - 8.0).max(8.0));
            let y0 = r.1 + r.3 - DOCK_STRIP;
            (
                r.0 + (r.2 - len) / 2.0,
                y0 + (DOCK_STRIP - 3.0) / 2.0,
                len,
                3.0,
            )
        }
    }
}

// ---------- 重命名 EDIT ----------

fn begin_rename_edit(hwnd: isize, target: RenameTarget, text: String, rect_px: (i32, i32, i32, i32)) {
    // ULW 分层窗口不渲染子窗口（FIX-007）：编辑框必须是独立顶层小窗口，
    // 以 owner 关系挂在栅栏窗口上、按屏幕坐标覆盖到标签位置。
    let origin = with_ui(|ui| ui.win_by_hwnd(hwnd).map(|w| (w.spec.x, w.spec.y))).flatten();
    let Some((wx, wy)) = origin else { return };
    unsafe {
        let hinstance = GetModuleHandleW(None).unwrap_or_default();
        let text_w = to_wide(&text);
        const ES_AUTOHSCROLL: u32 = 0x0080;
        let edit = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("EDIT"),
            windows::core::PCWSTR(text_w.as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                WS_POPUP.0 | WS_VISIBLE.0 | WS_BORDER.0 | ES_AUTOHSCROLL,
            ),
            wx + rect_px.0,
            wy + rect_px.1,
            rect_px.2,
            rect_px.3.max(24),
            Some(HWND(hwnd as *mut _)),
            None,
            Some(hinstance.into()),
            None,
        );
        let Ok(edit) = edit else { return };
        let _ = SetWindowSubclass(edit, Some(edit_proc), EDIT_SUBCLASS_ID, 0);
        let _ = SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(edit);
        let _ = SetFocus(Some(edit));
        with_ui(|ui| {
            ui.rename = Some(RenameCtx { edit: edit.0 as isize, target });
        });
    }
}

fn begin_item_rename(hwnd: isize) {
    let params = with_ui(|ui| {
        ui.prune_selection();
        if ui.selection.len() != 1 {
            return None;
        }
        let item_id = ui.selection[0].clone();
        let item = ui.selected_items().into_iter().next()?.clone();
        if item.kind == "virtual" {
            return None;
        }
        let fence_id = ui.sel_fence.clone()?;
        let fp = ui.fingerprint_of(hwnd)?;
        let fences = ui.model.monitors.get(&fp)?;
        let f = fences.iter().find(|f| f.id == fence_id)?;
        let idx = ui.display_items(f).iter().position(|it| it.id == item_id)?;
        let (r, collapsed) = ui.display_geometry(f);
        let viewport = ui.item_viewport(hwnd, r, collapsed)?;
        let scroll = *ui.scroll.get(&fence_id).unwrap_or(&0.0);
        let m = render::metrics_for_mode(r.2, ui.icon_logical, &f.view_mode);
        interaction::visible_cell(r, idx, scroll, &m, viewport)?;
        let (cx, cy) = render::cell_origin_m(r, idx, scroll, &m);
        let scale = ui.win_by_hwnd(hwnd)?.spec.scale;
        let edit = if m.tiles {
            (cx + m.icon + 14.0, cy + 8.0, m.cw - m.icon - 22.0, 20.0)
        } else {
            (cx, cy + m.icon + 6.0, m.cw, 20.0)
        };
        Some((
            item.display_name.clone(),
            fence_id,
            item_id,
            (
                (edit.0 * scale) as i32,
                (edit.1 * scale) as i32,
                (edit.2 * scale) as i32,
                (edit.3 * scale) as i32,
            ),
        ))
    })
    .flatten();
    if let Some((text, fence_id, item_id, rect)) = params {
        begin_rename_edit(hwnd, RenameTarget::Item { fence_id, item_id }, text, rect);
    }
}

fn begin_fence_rename(hwnd: isize, fence_id: String) {
    let params = with_ui(|ui| {
        let fp = ui.fingerprint_of(hwnd)?;
        let fences = ui.model.monitors.get(&fp)?;
        let f = fences.iter().find(|f| f.id == fence_id)?;
        let r = ui.model.fence_rect(f);
        let scale = ui.win_by_hwnd(hwnd)?.spec.scale;
        Some((
            f.title.clone(),
            (
                ((r.0 + 8.0) * scale) as i32,
                ((r.1 + 4.0) * scale) as i32,
                ((r.2 - 16.0) * scale) as i32,
                (20.0 * scale) as i32,
            ),
        ))
    })
    .flatten();
    if let Some((text, rect)) = params {
        begin_rename_edit(hwnd, RenameTarget::Fence(fence_id), text, rect);
    }
}

/// drain_events 借用期间不能建 EDIT（消息重入），投递到消息队列后执行。
fn begin_fence_rename_deferred(hwnd: isize, fence_id: String) {
    // 简化：直接排一个 0ms 定时器不可行（无参数通道），改为立即调用——
    // CreateDrag end 到达时不在 UI 借用中（drain_events 已结构化避让）。
    // 此处通过 PostMessage 自定义消息实现延迟。
    DEFERRED_RENAME.with(|cell| *cell.borrow_mut() = Some((hwnd, fence_id)));
    unsafe {
        let _ = PostMessageW(
            Some(HWND(hwnd as *mut _)),
            WM_APP_WAKE + 1,
            WPARAM(0),
            LPARAM(0),
        );
    }
}

thread_local! {
    static DEFERRED_RENAME: RefCell<Option<(isize, String)>> = const { RefCell::new(None) };
    /// TrackPopupMenu 模态期间禁止贴边轮询收回
    static MENU_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// v1.2 自家 OLE 拖出进行中：0=无 1=桌面项源 2=传送门项源（dragdrop 语义隔离）
    static OLE_SELF_DRAG: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

/// dragdrop 查询：当前自家 OLE 拖出源类型（DoDragDrop 模态重入同线程，读取安全）。
fn self_drag_kind() -> u8 {
    OLE_SELF_DRAG.with(|c| c.get())
}

/// DND-01/02：无 Ui 借用时同步选择，在 Drop 返回前保留源的数据生命周期。
/// 菜单只提供已经与源协商的复制/移动语义；取消/窗口销毁均不执行传输。
fn choose_folder_drop(
    hwnd: isize,
    sx: i32,
    sy: i32,
    intended: windows::Win32::System::Ole::DROPEFFECT,
) -> dragdrop::FolderDropChoice {
    let lang = with_ui(|ui| ui.win_by_hwnd(hwnd).map(|_| ui.model.lang.clone())).flatten();
    let Some(lang) = lang else { return dragdrop::FolderDropChoice::Cancel };
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return dragdrop::FolderDropChoice::Cancel };
        let create = to_wide(&model::tr(&lang, "createPortalHere"));
        let transfer_key = if intended == windows::Win32::System::Ole::DROPEFFECT_COPY {
            "copyToDesktop"
        } else {
            "moveToDesktop"
        };
        let transfer = to_wide(&model::tr(&lang, transfer_key));
        let _ = AppendMenuW(menu, MF_STRING, 1, windows::core::PCWSTR(create.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, 2, windows::core::PCWSTR(transfer.as_ptr()));
        let owner = HWND(hwnd as *mut _);
        let _ = SetForegroundWindow(owner);
        let was_active = MENU_ACTIVE.with(|c| c.replace(true));
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
            sx,
            sy,
            Some(0),
            owner,
            None,
        );
        MENU_ACTIVE.with(|c| c.set(was_active));
        let _ = DestroyMenu(menu);
        // TrackPopupMenu 会泵消息，选完后不能继续使用已退役窗口的上下文。
        if !with_ui(|ui| ui.win_by_hwnd(hwnd).is_some()).unwrap_or(false) {
            return dragdrop::FolderDropChoice::Cancel;
        }
        dragdrop::FolderDropChoice::from_command(cmd.0 as u32, intended)
    }
}

fn create_portal_at(hwnd: isize, folder: String, sx: i32, sy: i32) {
    with_ui(move |ui| {
        let Some(win) = ui.win_by_hwnd(hwnd) else { return };
        let lx = (sx - win.spec.x) as f32 / win.spec.scale;
        let ly = (sy - win.spec.y) as f32 / win.spec.scale;
        let fp = win.spec.fingerprint.clone();
        let id = ui.model.create_portal_fence(
            &fp,
            (lx - 40.0, ly - 20.0, 320.0, 260.0),
            folder,
        );
        ui.setup_portal(&id);
        ui.persist(false);
        ui.update_regions();
        ui.redraw_all();
    });
}

fn commit_rename(save: bool) {
    let ctx = with_ui(|ui| ui.rename.take()).flatten();
    let Some(ctx) = ctx else { return };
    unsafe {
        let edit = HWND(ctx.edit as *mut _);
        let mut new_name = String::new();
        if save {
            let len = GetWindowTextLengthW(edit);
            if len > 0 {
                let mut buf = vec![0u16; len as usize + 1];
                let n = GetWindowTextW(edit, &mut buf);
                new_name = String::from_utf16_lossy(&buf[..n as usize]);
            }
        }
        let _ = DestroyWindow(edit);
        let new_name = new_name.trim().to_string();
        if !save || new_name.is_empty() {
            with_ui(|ui| ui.redraw_all());
            return;
        }

        match ctx.target {
            RenameTarget::Fence(fence_id) => {
                with_ui(|ui| {
                    let fp = ui.model.primary_fp.clone();
                    ui.model.rename_fence(&fp, &fence_id, new_name.clone());
                    ui.persist(false);
                    ui.redraw_all();
                });
            }
            RenameTarget::Item { fence_id, item_id } => {
                let op = with_ui(|ui| {
                    let item = ui.selection_items_for(Some(&fence_id), std::slice::from_ref(&item_id))
                        .into_iter().next()?.clone();
                    if new_name == item.display_name {
                        return None;
                    }
                    let file_name = if !item.ext.is_empty()
                        && item.kind != "folder"
                        && !item
                            .display_name
                            .to_lowercase()
                            .ends_with(&format!(".{}", item.ext))
                    {
                        format!("{new_name}.{}", item.ext)
                    } else {
                        new_name.clone()
                    };
                    let dir = &item.path[..item.path.rfind('\\').map(|i| i + 1).unwrap_or(0)];
                    let predicted = format!("{dir}{file_name}");
                    if ui.items.contains_key(&item_id) {
                        // 桌面项：模型 id 乐观替换 + 快照更新
                        ui.model.replace_item_id(&item_id, &predicted);
                        if let Some(mut it) = ui.items.remove(&item_id) {
                            it.id = predicted.clone();
                            it.path = predicted.clone();
                            it.display_name = new_name.clone();
                            ui.items.insert(predicted.clone(), it);
                        }
                        ui.persist(false);
                    } else {
                        // v1.2 传送门项：只更新运行态（watcher 刷新兜底校正）
                        for ps in ui.portal.values_mut() {
                            if let Some(it) = ps.items.iter_mut().find(|i| i.id == item_id) {
                                it.id = predicted.clone();
                                it.path = predicted.clone();
                                it.display_name = new_name.clone();
                                break;
                            }
                        }
                    }
                    if let Some(icon) = ui.icons.remove(&item_id) {
                        ui.icons.insert(predicted.clone(), icon);
                    }
                    ui.selection.clear();
                    Some((item_id.clone(), file_name))
                })
                .flatten();
                if let Some((old_id, file_name)) = op {
                    let shell = with_ui(|ui| ui.shell.clone());
                    if let Some(shell) = shell {
                        if let Err(e) = shell.rename(old_id, file_name) {
                            tracing::warn!(error = %e, "rename failed");
                        }
                    }
                }
                with_ui(|ui| ui.redraw_all());
            }
        }
    }
}

unsafe extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid: usize,
    _data: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN => {
            if wparam.0 as u16 == VK_RETURN.0 {
                commit_rename(true);
                return LRESULT(0);
            }
            if wparam.0 as u16 == VK_ESCAPE.0 {
                commit_rename(false);
                return LRESULT(0);
            }
        }
        WM_KILLFOCUS => {
            commit_rename(true);
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

// ---------- 栅栏管理菜单（T7-4） ----------

fn show_fence_menu(hwnd: isize, fence_id: String, lx: f32, ly: f32) {
    let params = with_ui(|ui| {
        let fp = ui.fingerprint_of(hwnd)?;
        let (collapsed, tiles, dock, drawer_eff, portal, cur_sort) = ui
            .model
            .monitors
            .get(&fp)?
            .iter()
            .find(|f| f.id == fence_id)
            .map(|f| {
                (
                    f.collapsed,
                    f.view_mode == "tiles",
                    f.dock.clone(),
                    ui.dock_is_drawer(f),
                    f.portal_path.is_some(),
                    f.portal_sort.clone().unwrap_or_else(|| "name".into()),
                )
            })?;
        let win = ui.win_by_hwnd(hwnd)?;
        let sx = win.spec.x + (lx * win.spec.scale) as i32;
        let sy = win.spec.y + (ly * win.spec.scale) as i32;
        let lang = ui.model.lang.clone();
        Some((fp, collapsed, tiles, dock, drawer_eff, ui.edge_dock, sx, sy, lang, portal, cur_sort,
              ui.model.is_unassigned(&fence_id)))
    })
    .flatten();
    let Some((fp, collapsed, tiles, dock, drawer_eff, edge_dock, sx, sy, lang, portal, cur_sort, is_unassigned)) =
        params
    else {
        return;
    };

    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let protected_flags = if is_unassigned {
            MF_STRING | windows::Win32::UI::WindowsAndMessaging::MF_GRAYED
        } else {
            MF_STRING
        };
        let rename = to_wide(&model::tr(&lang, "rename"));
        let collapse = to_wide(&model::tr(&lang, if collapsed { "expand" } else { "collapse" }));
        let new_fence = to_wide(&model::tr(&lang, "newFenceHere"));
        let delete = to_wide(&model::tr(&lang, "deleteFence"));
        let _ = AppendMenuW(menu, MF_STRING, 1, windows::core::PCWSTR(rename.as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, 2, windows::core::PCWSTR(collapse.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, 3, windows::core::PCWSTR(new_fence.as_ptr()));
        // v1.2 新建文件夹传送门（所有栏的菜单均提供）
        let new_portal = to_wide(&model::tr(&lang, "newPortal"));
        let _ = AppendMenuW(menu, MF_STRING, 7, windows::core::PCWSTR(new_portal.as_ptr()));
        // 平铺视图开关（V3-4）
        let tile_view = to_wide(&model::tr(&lang, "tileView"));
        let tile_flags = if tiles {
            MF_STRING | windows::Win32::UI::WindowsAndMessaging::MF_CHECKED
        } else {
            MF_STRING
        };
        let _ = AppendMenuW(menu, tile_flags, 5, windows::core::PCWSTR(tile_view.as_ptr()));
        let details=to_wide(&model::tr(&lang,"detailsView"));
        let icons=to_wide(&model::tr(&lang,"iconsView"));
        let refresh=to_wide(&model::tr(&lang,"refresh"));
        let settings=to_wide(&model::tr(&lang,"previewOrganization"));
        let _=AppendMenuW(menu,MF_STRING,30,windows::core::PCWSTR(details.as_ptr()));
        let _=AppendMenuW(menu,MF_STRING,31,windows::core::PCWSTR(icons.as_ptr()));
        let _=AppendMenuW(menu,MF_STRING,32,windows::core::PCWSTR(refresh.as_ptr()));
        let _=AppendMenuW(menu,MF_STRING,33,windows::core::PCWSTR(settings.as_ptr()));
        // 预设大小子菜单（小/中/大）
        let preset = to_wide(&model::tr(&lang, "presetSize"));
        let s_small = to_wide(&model::tr(&lang, "sizeSmall"));
        let s_medium = to_wide(&model::tr(&lang, "sizeMedium"));
        let s_large = to_wide(&model::tr(&lang, "sizeLarge"));
        if let Ok(size_menu) = CreatePopupMenu() {
            let _ = AppendMenuW(size_menu, MF_STRING, 10, windows::core::PCWSTR(s_small.as_ptr()));
            let _ = AppendMenuW(size_menu, MF_STRING, 11, windows::core::PCWSTR(s_medium.as_ptr()));
            let _ = AppendMenuW(size_menu, MF_STRING, 12, windows::core::PCWSTR(s_large.as_ptr()));
            let _ = AppendMenuW(
                menu,
                windows::Win32::UI::WindowsAndMessaging::MF_POPUP,
                size_menu.0 as usize,
                windows::core::PCWSTR(preset.as_ptr()),
            );
        }
        // v1.2 传送门菜单段：排序方式 + 更换文件夹 + 转回普通栏；普通栏提供转换入口
        if portal {
            let sort_label = to_wide(&model::tr(&lang, "portalSortMenu"));
            let s_name = to_wide(&model::tr(&lang, "sortName"));
            let s_mtime = to_wide(&model::tr(&lang, "sortMtime"));
            let s_type = to_wide(&model::tr(&lang, "sortType"));
            let s_size = to_wide(&model::tr(&lang, "sortSize"));
            if let Ok(sort_menu) = CreatePopupMenu() {
                let checked = windows::Win32::UI::WindowsAndMessaging::MF_CHECKED;
                let flag = |key: &str| if cur_sort == key { MF_STRING | checked } else { MF_STRING };
                let _ = AppendMenuW(sort_menu, flag("name"), 25, windows::core::PCWSTR(s_name.as_ptr()));
                let _ = AppendMenuW(sort_menu, flag("mtime"), 26, windows::core::PCWSTR(s_mtime.as_ptr()));
                let _ = AppendMenuW(sort_menu, flag("type"), 27, windows::core::PCWSTR(s_type.as_ptr()));
                let _ = AppendMenuW(sort_menu, flag("size"), 28, windows::core::PCWSTR(s_size.as_ptr()));
                let _ = AppendMenuW(
                    menu,
                    windows::Win32::UI::WindowsAndMessaging::MF_POPUP,
                    sort_menu.0 as usize,
                    windows::core::PCWSTR(sort_label.as_ptr()),
                );
            }
            let change = to_wide(&model::tr(&lang, "changePortalFolder"));
            let to_fence = to_wide(&model::tr(&lang, "convertToFence"));
            let _ = AppendMenuW(menu, MF_STRING, 8, windows::core::PCWSTR(change.as_ptr()));
            let _ = AppendMenuW(menu, MF_STRING, 9, windows::core::PCWSTR(to_fence.as_ptr()));
        } else {
            let to_portal = to_wide(&model::tr(&lang, "convertToPortal"));
            let _ = AppendMenuW(menu, protected_flags, 8, windows::core::PCWSTR(to_portal.as_ptr()));
        }
        // 贴边收纳（v1.1）：未贴边 → 收纳到左/右/上；已贴边 → 收纳方式 + 取消贴边
        if edge_dock {
            if dock.is_some() {
                // v1.1.1 收纳方式子菜单（单栏覆盖）
                let style_label = to_wide(&model::tr(&lang, "dockStyleMenu"));
                let s_slide = to_wide(&model::tr(&lang, "dockSlide"));
                let s_drawer = to_wide(&model::tr(&lang, "dockDrawer"));
                if let Ok(style_menu) = CreatePopupMenu() {
                    let checked = windows::Win32::UI::WindowsAndMessaging::MF_CHECKED;
                    let slide_flags = if drawer_eff { MF_STRING } else { MF_STRING | checked };
                    let drawer_flags = if drawer_eff { MF_STRING | checked } else { MF_STRING };
                    let _ = AppendMenuW(style_menu, slide_flags, 23, windows::core::PCWSTR(s_slide.as_ptr()));
                    let _ = AppendMenuW(style_menu, drawer_flags, 24, windows::core::PCWSTR(s_drawer.as_ptr()));
                    let _ = AppendMenuW(
                        menu,
                        windows::Win32::UI::WindowsAndMessaging::MF_POPUP,
                        style_menu.0 as usize,
                        windows::core::PCWSTR(style_label.as_ptr()),
                    );
                }
                let undock = to_wide(&model::tr(&lang, "undock"));
                let _ = AppendMenuW(menu, MF_STRING, 6, windows::core::PCWSTR(undock.as_ptr()));
            } else {
                let dock_label = to_wide(&model::tr(&lang, "dockEdge"));
                let d_left = to_wide(&model::tr(&lang, "dockLeft"));
                let d_right = to_wide(&model::tr(&lang, "dockRight"));
                let d_top = to_wide(&model::tr(&lang, "dockTop"));
                if let Ok(dock_menu) = CreatePopupMenu() {
                    let _ = AppendMenuW(dock_menu, MF_STRING, 20, windows::core::PCWSTR(d_left.as_ptr()));
                    let _ = AppendMenuW(dock_menu, MF_STRING, 21, windows::core::PCWSTR(d_right.as_ptr()));
                    let _ = AppendMenuW(dock_menu, MF_STRING, 22, windows::core::PCWSTR(d_top.as_ptr()));
                    let _ = AppendMenuW(
                        menu,
                        windows::Win32::UI::WindowsAndMessaging::MF_POPUP,
                        dock_menu.0 as usize,
                        windows::core::PCWSTR(dock_label.as_ptr()),
                    );
                }
            }
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, protected_flags, 4, windows::core::PCWSTR(delete.as_ptr()));

        let owner = HWND(hwnd as *mut _);
        let _ = SetForegroundWindow(owner);
        MENU_ACTIVE.with(|c| c.set(true));
        let cmd = TrackPopupMenu(
            menu,
            TPM_LEFTALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
            sx,
            sy,
            Some(0),
            owner,
            None,
        );
        MENU_ACTIVE.with(|c| c.set(false));
        let _ = DestroyMenu(menu);

        match cmd.0 {
            1 => begin_fence_rename(hwnd, fence_id),
            2 => {
                with_ui(|ui| {
                    ui.toggle_collapse_animated(&fp, &fence_id, hwnd);
                });
            }
            3 => {
                let new_id = with_ui(|ui| {
                    let id = ui.model.create_fence(&fp, (lx, ly, 320.0, 260.0), Vec::new());
                    ui.persist(false);
                    ui.update_regions();
                    ui.redraw_all();
                    id
                });
                if let Some(id) = new_id {
                    begin_fence_rename(hwnd, id);
                }
            }
            4 => {
                with_ui(|ui| {
                    if let Some((_title, snapshot)) = ui.model.delete_fence(&fp, &fence_id) {
                        ui.invalidate_fence_interaction(&fence_id);
                        // v1.2 删除传送门栏：注销监听与运行态（撤销时经 setup_all_portals 重挂）
                        if portal {
                            ui.teardown_portal(&fence_id);
                        }
                        let lang = ui.model.lang.clone();
                        ui.show_toast(
                            Toast {
                                msg: model::tr(&lang, "deleted"),
                                action_label: model::tr(&lang, "undo"),
                                action: ToastAction::UndoDelete {
                                    snapshot,
                                    fingerprint: fp.clone(),
                                },
                            },
                            hwnd,
                            5000,
                        );
                        ui.persist(false);
                    }
                });
            }
            7 => {
                // v1.2 新建文件夹传送门：shell 线程弹文件夹选择框，结果回投
                with_ui(|ui| {
                    ui.shell.pick_folder(PickPurpose::NewPortalAt {
                        fp: fp.clone(),
                        x: lx,
                        y: ly,
                    });
                });
            }
            8 => {
                // v1.2 转换为传送门 / 更换文件夹（按栏类型分派）
                with_ui(|ui| {
                    let purpose = if portal {
                        PickPurpose::ChangeFolder { fp: fp.clone(), fence_id: fence_id.clone() }
                    } else {
                        PickPurpose::Convert { fp: fp.clone(), fence_id: fence_id.clone() }
                    };
                    ui.shell.pick_folder(purpose);
                });
            }
            9 => {
                // v1.2 转换回普通栅栏
                with_ui(|ui| {
                    if ui.model.convert_to_normal(&fp, &fence_id) {
                        ui.teardown_portal(&fence_id);
                        ui.persist(false);
                        ui.update_regions();
                        ui.redraw_all();
                    }
                });
            }
            30|31=>{
                with_ui(|ui|{
                    if let Some(f)=ui.model.monitors.get_mut(&fp).and_then(|fs|fs.iter_mut().find(|f|f.id==fence_id)) {
                        f.view_mode=if cmd.0==30{"details"}else{"icons"}.into();
                    }
                    ui.scroll.remove(&fence_id);ui.persist(false);ui.redraw_all();
                });
            }
            32=>{with_ui(|ui|{
                ui.icon_failures.clear();
                if portal {ui.request_portal_refresh(&fence_id);}else{let manage=ui.app.state::<ConfigState>().settings.lock().manage_system_icons;ui.refresh_items(manage);}
                ui.redraw_all();
            });}
            33=>{with_ui(|ui|{let _=crate::settings_window::request_open(&ui.app,"desktop");});}
            25..=28 => {
                // v1.2 排序方式切换（按栏持久化，切换即重枚举）
                let sort = match cmd.0 {
                    25 => "name",
                    26 => "mtime",
                    27 => "type",
                    _ => "size",
                };
                with_ui(|ui| {
                    ui.model.set_portal_sort(&fp, &fence_id, sort);
                    ui.request_portal_refresh(&fence_id);
                    ui.persist(false);
                });
            }
            6 => {
                // 取消贴边：滑出到贴边位并解除收纳
                with_ui(|ui| {
                    ui.model.set_dock(&fp, &fence_id, None);
                    ui.dock_peek.remove(&fence_id);
                    ui.dock_anim.remove(&fence_id);
                    ui.persist(false);
                    ui.update_regions();
                    ui.redraw_all();
                });
            }
            20 | 21 | 22 => {
                let edge = match cmd.0 {
                    20 => "left",
                    21 => "right",
                    _ => "top",
                };
                with_ui(|ui| {
                    ui.model.set_dock(&fp, &fence_id, Some(edge.into()));
                    // 菜单交互后光标通常仍在附近：先滑出，由轮询决定何时收回
                    ui.peek_immediately(&fence_id);
                    ui.persist(false);
                    ui.update_regions();
                    ui.redraw_all();
                });
            }
            23 | 24 => {
                // v1.1.1 单栏收纳方式切换
                let style = if cmd.0 == 23 { "slide" } else { "drawer" };
                with_ui(|ui| {
                    ui.model.set_dock_style(&fp, &fence_id, Some(style.into()));
                    ui.persist(false);
                    ui.update_regions();
                    ui.redraw_all();
                });
            }
            5 => {
                with_ui(|ui| {
                    if let Some(fences) = ui.model.monitors.get_mut(&fp) {
                        if let Some(f) = fences.iter_mut().find(|f| f.id == fence_id) {
                            f.view_mode = if f.view_mode == "tiles" {
                                "icons".into()
                            } else {
                                "tiles".into()
                            };
                        }
                    }
                    ui.persist(false);
                    ui.redraw_all();
                });
            }
            10 | 11 | 12 => {
                // 预设大小：保持左上角不动（resize_fence 内含最小值与屏内钳制）
                let (w, h) = match cmd.0 {
                    10 => (240.0, 200.0),
                    11 => (320.0, 260.0),
                    _ => (480.0, 400.0),
                };
                with_ui(|ui| {
                    let rect = ui
                        .model
                        .monitors
                        .get(&fp)
                        .and_then(|fs| fs.iter().find(|f| f.id == fence_id))
                        .map(|f| ui.model.fence_rect(f));
                    if let Some(r) = rect {
                        ui.model.resize_fence(&fp, &fence_id, (r.0, r.1, w, h), false);
                        ui.persist(false);
                        ui.update_regions();
                        ui.redraw_all();
                    }
                });
            }
            _ => {}
        }
    }
}

// ---------- 窗口过程 ----------

unsafe extern "system" fn fence_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let h = hwnd.0 as isize;
    if !crate::tray::desktop_enabled() && matches!(msg, WM_KEYDOWN | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEMOVE | WM_MOUSEWHEEL | WM_RBUTTONUP) {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    match msg {
        0x02E0=>{
            // 候选窗口创建时的初始 DPI 消息不能使正在准备的代际自行失效。
            if with_ui(|ui|ui.windows.iter().any(|win|win.hwnd==h)).unwrap_or(false){mark_display_change();notify(NativeEvent::Monitors);}
            return LRESULT(0);
        }
        0x007E=>{mark_display_change();notify(NativeEvent::Monitors);return LRESULT(0);}
        WM_SETTINGCHANGE => {
            with_ui(|ui| {
                let settings = ui.app.state::<ConfigState>().settings.lock().clone();
                if settings.theme_preset == "system" && settings.theme_mode == "system" {
                    ui.style.dark = settings_dark(&settings);
                    for (blur, _) in ui.blurs.values() { blur::apply_acrylic(*blur, ui.style.dark, ui.style.opacity); }
                    ui.redraw_all();
                }
            });
            return LRESULT(0);
        }
        WM_WINDOWPOSCHANGING => {
            // z 序粘附（FIX-010）：恒定驻留在桌面图标宿主正上方
            let wp = &mut *(lparam.0 as *mut WINDOWPOS);
            match click_through::glue_target(h) {
                -1 => wp.flags |= SWP_NOZORDER,
                -2 => {
                    wp.hwndInsertAfter =
                        windows::Win32::UI::WindowsAndMessaging::HWND_TOP;
                    wp.flags &= !SWP_NOZORDER;
                }
                0 => {
                    wp.hwndInsertAfter = HWND_BOTTOM;
                    wp.flags &= !SWP_NOZORDER;
                }
                raw => {
                    wp.hwndInsertAfter = HWND(raw as *mut _);
                    wp.flags &= !SWP_NOZORDER;
                }
            }
            return LRESULT(0);
        }
        WM_SYSCOMMAND => {
            if (wparam.0 as u32 & 0xFFF0) == SC_MINIMIZE {
                return LRESULT(0);
            }
        }
        WM_STYLECHANGING => {
            if wparam.0 as isize == GWL_EXSTYLE.0 as isize {
                let ss = &mut *(lparam.0 as *mut STYLESTRUCT);
                ss.styleNew |= REQUIRED_EX as u32;
                match click_through::desired_pass_through(h) {
                    Some(true) => ss.styleNew |= WS_EX_TRANSPARENT.0,
                    Some(false) => ss.styleNew &= !WS_EX_TRANSPARENT.0,
                    None => {}
                }
            }
        }
        WM_SETCURSOR => {
            let dir = with_ui(|ui| ui.hover_resize).flatten();
            if let Some(dir) = dir {
                let cursor = match dir {
                    1 | 2 | 3 => IDC_SIZENS,
                    4 | 8 | 12 => IDC_SIZEWE,
                    5 | 10 => IDC_SIZENWSE,
                    6 | 9 => IDC_SIZENESW,
                    _ => IDC_ARROW,
                };
                if let Ok(c) = LoadCursorW(None, cursor) {
                    windows::Win32::UI::WindowsAndMessaging::SetCursor(Some(c));
                    return LRESULT(1);
                }
            }
        }
        WM_MOUSEMOVE => {
            let (lx, ly) = mouse_logical(h, lparam);
            let pending_drag = with_ui(|ui| on_mouse_move(ui, h, lx, ly)).flatten();
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            if let Some(ids) = pending_drag {
                // FIX-022：OLE 拖出在本线程（输入线程/捕获所有者）同步执行，
                // 且必须在 with_ui 借用之外——模态期间栅栏消息可正常重入
                // v1.2：标记拖出源类型，dragdrop 对自家窗口做语义隔离
                let portal_src = with_ui(|ui| ids.iter().any(|id| ui.is_portal_item(id)))
                    .unwrap_or(false);
                OLE_SELF_DRAG.with(|c| c.set(if portal_src { 2 } else { 1 }));
                crate::shell::dragout::drag_out_inline(&ids);
                OLE_SELF_DRAG.with(|c| c.set(0));
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            with_ui(|ui| {
                if ui.hover.is_some() || ui.hover_resize.is_some() {
                    ui.hover = None;
                    ui.hover_resize = None;
                    ui.redraw(h);
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let _ = SetFocus(Some(hwnd));
            let (lx, ly) = mouse_logical(h, lparam);
            let title_action=with_ui(|ui| {
                let Hit::Titlebar(id)=ui.hit_test(h,lx,ly) else {return None};
                let fp=ui.fingerprint_of(h)?;
                let fence=ui.model.monitors.get(&fp)?.iter().find(|f|f.id==id)?;
                if ui.is_dock_hidden(fence) {return None;}
                let action=render::title_action_at(ui.display_geometry(fence).0,fence.portal_path.is_some(),
                    ui.portal.get(&id).is_some_and(|p|p.total>crate::config::PORTAL_MAX_ITEMS),lx,ly)?;
                Some((fp,id,action))
            }).flatten();
            if let Some((fp,id,action))=title_action {
                match action {render::TitleAction::More=>show_fence_menu(h,id,lx,ly),
                    render::TitleAction::Collapse=>{with_ui(|ui|ui.toggle_collapse_animated(&fp,&id,h));}}
                return LRESULT(0);
            }
            let _ = SetCapture(hwnd);
            let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
            with_ui(|ui| on_lbutton_down(ui, h, lx, ly, ctrl));
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let delta = (wparam.0 >> 16) as i16 as f32 / 120.0;
            let sx = (lparam.0 & 0xFFFF) as i16 as i32;
            let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            with_ui(|ui| on_wheel(ui, h, sx, sy, delta));
            return LRESULT(0);
        }
        WM_LBUTTONDBLCLK => {
            let (lx, ly) = mouse_logical(h, lparam);
            let action = with_ui(|ui| {
                match ui.hit_test(h, lx, ly) {
                    Hit::Item(_, item_id) => Some((0u8, item_id)),
                    Hit::Titlebar(fence_id) => Some((1u8, fence_id)),
                    _ => None,
                }
            })
            .flatten();
            match action {
                Some((0, item_id)) => {
                    with_ui(|ui| ui.launch(&item_id));
                }
                Some((1, fence_id)) => {
                    with_ui(|ui| {
                        let fp = ui.fingerprint_of(h);
                        if let Some(fp) = fp {
                            ui.toggle_collapse_animated(&fp, &fence_id, h);
                        }
                    });
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            let _ = ReleaseCapture();
            let (lx, ly) = mouse_logical(h, lparam);
            on_lbutton_up(h, lx, ly);
            return LRESULT(0);
        }
        WM_RBUTTONUP => {
            let (lx, ly) = mouse_logical(h, lparam);
            let route = with_ui(|ui| match ui.hit_test(h, lx, ly) {
                Hit::Item(fence_id, item_id) => {
                    ui.prune_selection();
                    if !(ui.sel_fence.as_deref() == Some(fence_id.as_str())
                        && ui.selection.iter().any(|i| i == &item_id))
                    {
                        ui.sel_fence = Some(fence_id);
                        ui.selection = vec![item_id.clone()];
                    }
                    ui.redraw(h);
                    let win = ui.win_by_hwnd(h)?;
                    let sx = win.spec.x + (lx * win.spec.scale) as i32;
                    let sy = win.spec.y + (ly * win.spec.scale) as i32;
                    let ids = ui.selected_items().iter().map(|it| it.id.clone()).collect();
                    Some((0u8, String::new(), ids, sx, sy))
                }
                Hit::Titlebar(fence_id) | Hit::Body(fence_id) => {
                    Some((1u8, fence_id, Vec::new(), 0, 0))
                }
                _ => None,
            })
            .flatten();
            match route {
                Some((0, _, ids, sx, sy)) => {
                    with_ui(|ui| ui.shell.context_menu(ids, sx, sy));
                }
                Some((1, fence_id, ..)) => {
                    show_fence_menu(h, fence_id, lx, ly);
                }
                _ => {}
            }
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk==0x5D || (vk==0x79 && GetKeyState(0x10)<0) {
                let target=with_ui(|ui|ui.focused.as_ref().map(|(f,_)|f.clone()).or_else(||ui.sel_fence.clone()));
                if let Some(Some(id))=target {let point=with_ui(|ui|ui.fingerprint_of(h).and_then(|fp|ui.model.monitors.get(&fp)).and_then(|fs|fs.iter().find(|f|f.id==id)).map(|f|ui.display_geometry(f).0));
                    if let Some(Some((x,y,..)))=point {show_fence_menu(h,id,x+10.,y+render::TITLEBAR_H);}}
                return LRESULT(0);
            }
            if matches!(vk,0x25..=0x28|0x09) {
                with_ui(|ui|ui.move_focus(h,vk));
                return LRESULT(0);
            }
            if vk == VK_F2.0 {
                begin_item_rename(h);
                return LRESULT(0);
            }
            // Ctrl+C：复制所选到剪贴板（与右键菜单"复制"同一通路）
            if vk == 0x43 && GetKeyState(VK_CONTROL.0 as i32) < 0 {
                with_ui(|ui| ui.copy_selection_to_clipboard());
                return LRESULT(0);
            }
            with_ui(|ui| {
                ui.prune_selection();
                if vk == VK_DELETE.0 {
                    ui.delete_selection();
                } else if vk == VK_RETURN.0 {
                    if let Some(id) = ui.focused.as_ref().map(|(_,id)|id.clone()).or_else(||ui.selected_items().first().map(|it|it.id.clone())) {
                        ui.launch(&id);
                    }
                } else if vk == VK_ESCAPE.0 {
                    ui.sel_fence = None;
                    ui.selection.clear();
                    ui.focused=None;
                    ui.interaction = Interaction::None;
                    ui.dock_hint = None;
                    ui.update_regions();
                    ui.redraw_all();
                }
            });
            return LRESULT(0);
        }
        WM_TIMER => {
            if wparam.0==TIMER_TOPOLOGY {let _=KillTimer(Some(hwnd),TIMER_TOPOLOGY);with_ui(|ui|ui.begin_topology_transition());return LRESULT(0);}
            if wparam.0==TIMER_ICONS {let _=KillTimer(Some(hwnd),TIMER_ICONS);with_ui(|ui|ui.redraw_all());return LRESULT(0);}
            if wparam.0 == TIMER_DESKTOP {
                let _ = KillTimer(Some(hwnd), TIMER_DESKTOP);
                with_ui(|ui| {
                    ui.refresh_desktop();
                    ui.update_regions();
                    ui.redraw_all();
                    ui.sync_desktop_takeover();
                });
                return LRESULT(0);
            }
            if wparam.0 == TIMER_SAVE {
                let _ = KillTimer(Some(hwnd), TIMER_SAVE);
                with_ui(|ui| ui.do_persist());
                return LRESULT(0);
            }
            if wparam.0 == TIMER_ANIM {
                let live = with_ui(|ui| ui.anim_tick()).unwrap_or(false);
                if !live {
                    let _ = KillTimer(Some(hwnd), TIMER_ANIM);
                }
                return LRESULT(0);
            }
            if wparam.0 == TIMER_TOAST {
                let _ = KillTimer(Some(hwnd), TIMER_TOAST);
                with_ui(|ui| {
                    ui.toast = None;
                    ui.toast_timer_hwnd = None;
                    ui.update_regions();
                    ui.redraw_all();
                });
                return LRESULT(0);
            }
            if wparam.0 == TIMER_DOCK {
                let live = with_ui(|ui| ui.dock_poll()).unwrap_or(false);
                if !live {
                    let _ = KillTimer(Some(hwnd), TIMER_DOCK);
                }
                return LRESULT(0);
            }
            if wparam.0 == TIMER_PORTAL {
                let live = with_ui(|ui| ui.portal_rescue_poll()).unwrap_or(false);
                if !live {
                    let _ = KillTimer(Some(hwnd), TIMER_PORTAL);
                }
                return LRESULT(0);
            }
        }
        WM_APP_WAKE => {
            with_ui(|ui| ui.drain_events());
            return LRESULT(0);
        }
        m if m == WM_APP_WAKE + 1 => {
            let pending = DEFERRED_RENAME.with(|c| c.borrow_mut().take());
            if let Some((win_h, fence_id)) = pending {
                begin_fence_rename(win_h, fence_id);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

// ---------- 交互处理 ----------

/// 鼠标移动处理。返回 Some(ids) 表示需要在 with_ui 借用外发起 OLE 拖出（FIX-022）。
fn on_mouse_move(ui: &mut Ui, h: isize, lx: f32, ly: f32) -> Option<Vec<String>> {
    let fp = ui.fingerprint_of(h);
    match &mut ui.interaction {
        Interaction::FencePress { fence, off, start, moved } => {
            if !*moved && (lx - start.0).hypot(ly - start.1) < DRAG_THRESHOLD {
                return None;
            }
            *moved = true;
            let fence = fence.clone();
            let off = *off;
            if let Some(fp) = fp {
                // 拖动开始即解除贴边（松手时依光标位置重新判定是否贴边）
                if ui.model.dock_of(&fp, &fence).is_some() {
                    ui.model.set_dock(&fp, &fence, None);
                    ui.dock_peek.remove(&fence);
                    ui.dock_anim.remove(&fence);
                }
                // 拖动过程不做网格吸附（平滑跟手），松手时统一吸附
                ui.model.move_fence(&fp, &fence, lx - off.0, ly - off.1, false);
                // 触边预反馈（v1.1.1）：光标顶到可贴边边缘时点亮该边提示带
                let hint: Option<&'static str> = if ui.edge_dock {
                    let lw = ui.model.primary_logical.0;
                    if lx <= DOCK_TRIGGER {
                        Some("left")
                    } else if lx >= lw - DOCK_TRIGGER {
                        Some("right")
                    } else if ly <= DOCK_TRIGGER {
                        Some("top")
                    } else {
                        None
                    }
                } else {
                    None
                };
                ui.dock_hint = hint.map(|e| (h, e));
                ui.redraw(h);
            }
        }
        Interaction::FenceResize { fence, dir, orig, start } => {
            let fence = fence.clone();
            let dir = *dir;
            let (ox, oy, ow, oh) = *orig;
            let (dx, dy) = (lx - start.0, ly - start.1);
            let mut r = (ox, oy, ow, oh);
            if dir & 8 != 0 { r.2 = ow + dx; }
            if dir & 2 != 0 { r.3 = oh + dy; }
            if dir & 4 != 0 {
                r.0 = ox + dx.min(ow - 160.0);
                r.2 = ow - dx;
            }
            if dir & 1 != 0 {
                r.1 = oy + dy.min(oh - 120.0);
                r.3 = oh - dy;
            }
            if let Some(fp) = fp {
                // 缩放过程同样不做网格吸附，松手时统一吸附
                ui.model.resize_fence(&fp, &fence, r, false);
                ui.redraw(h);
            }
        }
        Interaction::IconPress { fence, item, start, moved } => {
            if !*moved && (lx - start.0).hypot(ly - start.1) < DRAG_THRESHOLD {
                return None;
            }
            *moved = true;
            let item = item.clone();
            let fence = fence.clone();
            let candidates = if ui.selection.contains(&item) {
                ui.selection.clone()
            } else {
                vec![item.clone()]
            };
            let ids: Vec<String> = ui.selection_items_for(Some(&fence), &candidates)
                .iter().map(|it| it.id.clone()).collect();
            if ids.is_empty() {
                ui.interaction = Interaction::None;
                ui.update_regions();
                return None;
            }
            ui.interaction = Interaction::IconDrag {
                fence,
                ids,
                pos: (lx, ly),
                target: None,
                last_check: Instant::now(),
            };
            ui.drag_window = Some(h);
            ui.update_regions();
            ui.redraw(h);
        }
        Interaction::IconDrag { fence, ids, pos, last_check, .. } => {
            *pos = (lx, ly);
            let source = fence.clone();
            let candidates = ids.clone();
            let do_check = last_check.elapsed().as_millis() > 150;
            if do_check {
                *last_check = Instant::now();
            }
            // （此处起不再触碰 match 借用的引用）
            let ids_c: Vec<String> = ui.selection_items_for(Some(&source), &candidates)
                .iter().map(|it| it.id.clone()).collect();
            if ids_c.is_empty() {
                ui.invalidate_fence_interaction(&source);
                ui.redraw(h);
                return None;
            }
            // v1.2 传送门条目源：内部落靶全禁（仅可拖出到外部窗口）
            let portal_src = ids_c
                .first()
                .map(|id| ui.is_portal_item(id))
                .unwrap_or(false);
            if do_check {
                let foreign = ui
                    .win_by_hwnd(h)
                    .map(|win| {
                        let sx = win.spec.x + (lx * win.spec.scale) as i32;
                        let sy = win.spec.y + (ly * win.spec.scale) as i32;
                        crate::desktop::hit_test::foreign_window_at(sx, sy)
                    })
                    .unwrap_or(false);
                if foreign {
                    ui.interaction = Interaction::None;
                    ui.update_regions();
                    ui.redraw(h);
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    // FIX-022：移交 wndproc 在 with_ui 借用外、本输入线程上
                    // 同步发起 OLE 拖出（勿再投递到其他线程执行 DoDragDrop）
                    return Some(ids_c);
                }
            }
            let new_target = if portal_src {
                None
            } else {
                ui.desktop_point(h, lx, ly).and_then(|(target_h, x, y)| ui.drop_info(target_h, x, y, &ids_c)).map(|(f, _)| f)
            };
            if let Interaction::IconDrag { target, ids, .. } = &mut ui.interaction {
                *target = new_target;
                *ids = ids_c;
            }
            ui.redraw_all();
        }
        Interaction::Marquee { fence, start, cur } => {
            *cur = (lx, ly);
            let fence = fence.clone();
            let rect = (
                start.0.min(cur.0),
                start.1.min(cur.1),
                (cur.0 - start.0).abs(),
                (cur.1 - start.1).abs(),
            );
            // 框选命中
            if let Some(fp) = fp {
                if let Some(fences) = ui.model.monitors.get(&fp) {
                    if let Some(f) = fences.iter().find(|f| f.id == fence) {
                        let (r, collapsed) = ui.display_geometry(f);
                        let scroll = *ui.scroll.get(&fence).unwrap_or(&0.0);
                        let m = render::metrics_for_mode(r.2, ui.icon_logical, &f.view_mode);
                        let hit = ui.item_viewport(h, r, collapsed).map(|viewport| {
                            interaction::marquee_items(&ui.display_items(f), r, scroll, &m, viewport, rect)
                        }).unwrap_or_default();
                        ui.sel_fence = Some(fence.clone());
                        ui.selection = hit;
                    }
                }
            }
            ui.redraw(h);
        }
        _ => {
            // 悬停与缩放手柄光标
            let hit = ui.hit_test(h, lx, ly);
            // 贴边收纳：悬停到收起细条上的栏 → 滑出
            if ui.edge_dock {
                if let Hit::Titlebar(fid) | Hit::Body(fid) | Hit::Item(fid, _) = &hit {
                    let fid = fid.clone();
                    let hidden = ui
                        .fingerprint_of(h)
                        .and_then(|fp| ui.model.monitors.get(&fp))
                        .and_then(|fs| fs.iter().find(|f| f.id == fid))
                        .map(|f| ui.is_dock_hidden(f))
                        .unwrap_or(false);
                    if hidden {
                        ui.open_peek(h, &fid);
                        return None;
                    }
                }
            }
            let (hover, resize) = match hit {
                Hit::Item(f, i) => (Some((f, Some(i))), None),
                Hit::Titlebar(f) | Hit::Body(f) => (Some((f, None)), None),
                Hit::Resize(_, dir) => (None, Some(dir)),
                _ => (None, None),
            };
            if hover != ui.hover || resize != ui.hover_resize {
                ui.hover = hover;
                ui.hover_resize = resize;
                ui.redraw(h);
            }
        }
    }
    None
}

fn on_lbutton_down(ui: &mut Ui, h: isize, lx: f32, ly: f32, ctrl: bool) {
    ui.prune_selection();
    let hit = ui.hit_test(h, lx, ly);
    // 贴边收纳：点击收起细条 → 只滑出，不进入其它交互（与悬停路径同受开关门控）
    if ui.edge_dock {
        if let Hit::Titlebar(fid) | Hit::Body(fid) | Hit::Item(fid, _) = &hit {
            let fid = fid.clone();
            let hidden = ui
                .fingerprint_of(h)
                .and_then(|fp| ui.model.monitors.get(&fp))
                .and_then(|fs| fs.iter().find(|f| f.id == fid))
                .map(|f| ui.is_dock_hidden(f))
                .unwrap_or(false);
            if hidden {
                ui.open_peek(h, &fid);
                return;
            }
        }
    }
    match hit {
        Hit::ToastUndo => {
            if let Some(t) = ui.toast.take() {
                ui.dismiss_toast_timer();
                match t.action {
                    ToastAction::UndoDelete { snapshot, fingerprint } => {
                        ui.model.restore_fences(&fingerprint, snapshot, &ui.items);
                        ui.prune_selection();
                        // v1.2 快照恢复可能撤销"转换为传送门"或恢复被删传送门：
                        // 先清理已非传送门的陈旧运行态，再全量重挂监听（幂等）
                        let stale: Vec<String> = ui
                            .portal
                            .keys()
                            .filter(|id| ui.portal_lookup(id).is_none())
                            .cloned()
                            .collect();
                        for id in stale {
                            ui.teardown_portal(&id);
                        }
                        ui.setup_all_portals();
                        ui.persist(false);
                    }
                    ToastAction::OpenUrl(url) => {
                        let _ = crate::update::open_url_checked(&url);
                    }
                }
                ui.update_regions();
                ui.redraw_all();
            }
        }
        Hit::Resize(fence_id, dir) => {
            let fp = ui.fingerprint_of(h);
            if let Some(fp) = fp {
                if let Some(f) = ui
                    .model
                    .monitors
                    .get(&fp)
                    .and_then(|fs| fs.iter().find(|f| f.id == fence_id))
                {
                    let orig = ui.model.fence_rect(f);
                    ui.interaction = Interaction::FenceResize {
                        fence: fence_id,
                        dir,
                        orig,
                        start: (lx, ly),
                    };
                    ui.update_regions();
                }
            }
        }
        Hit::Titlebar(fence_id) => {
            let fp = ui.fingerprint_of(h);
            if let Some(fp) = fp {
                if let Some(f) = ui
                    .model
                    .monitors
                    .get(&fp)
                    .and_then(|fs| fs.iter().find(|f| f.id == fence_id))
                {
                    let r = ui.model.fence_rect(f);
                    ui.interaction = Interaction::FencePress {
                        fence: fence_id,
                        off: (lx - r.0, ly - r.1),
                        start: (lx, ly),
                        moved: false,
                    };
                    ui.update_regions();
                }
            }
        }
        Hit::Item(fence_id, item_id) => {
            ui.focused=Some((fence_id.clone(),item_id.clone()));
            if ctrl && ui.sel_fence.as_deref() == Some(fence_id.as_str()) {
                if let Some(pos) = ui.selection.iter().position(|i| i == &item_id) {
                    ui.selection.remove(pos);
                } else {
                    ui.selection.push(item_id.clone());
                }
            } else if !ui.selection.contains(&item_id)
                || ui.sel_fence.as_deref() != Some(fence_id.as_str())
            {
                ui.sel_fence = Some(fence_id.clone());
                ui.selection = vec![item_id.clone()];
            }
            ui.interaction = Interaction::IconPress {
                fence: fence_id,
                item: item_id,
                start: (lx, ly),
                moved: false,
            };
            ui.update_regions();
            ui.redraw(h);
        }
        Hit::Body(fence_id) => {
            ui.sel_fence = None;
            ui.selection.clear();
            ui.interaction = Interaction::Marquee {
                fence: fence_id,
                start: (lx, ly),
                cur: (lx, ly),
            };
            ui.update_regions();
            ui.redraw(h);
        }
        Hit::Nothing => {
            ui.sel_fence = None;
            ui.selection.clear();
            ui.redraw(h);
        }
    }
}

fn on_lbutton_up(h: isize, lx: f32, ly: f32) {
    let (h, lx, ly) = with_ui(|ui| {
        if matches!(ui.interaction, Interaction::IconDrag { .. }) { ui.desktop_point(h, lx, ly) } else { Some((h, lx, ly)) }
    }).flatten().unwrap_or((h, lx, ly));
    let finish = with_ui(|ui| {
        ui.dock_hint = None;
        ui.drag_window = None;
        let interaction = std::mem::take(&mut ui.interaction);
        match interaction {
            Interaction::FencePress { fence, moved, .. } => {
                if moved {
                    // 贴边收纳（v1.1）：松手时光标顶到屏幕左/右/上边缘 → 收纳到该边。
                    // 边缘判定与栅栏几何同用模型坐标系（primary_logical，审计 v1.1 #2）
                    let dock_edge = if ui.edge_dock {
                        let lw = ui.model.primary_logical.0;
                        if lx <= DOCK_TRIGGER {
                            Some("left")
                        } else if lx >= lw - DOCK_TRIGGER {
                            Some("right")
                        } else if ly <= DOCK_TRIGGER {
                            Some("top")
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(fp) = ui.fingerprint_of(h) {
                        if let Some(edge) = dock_edge {
                            ui.model.set_dock(&fp, &fence, Some(edge.into()));
                            // 光标仍在栏上：先保持滑出，离开后由轮询收回
                            ui.peek_immediately(&fence);
                        } else if ui.snap_grid {
                            // 松手时应用网格吸附（拖动过程为平滑移动）
                            let r = ui
                                .model
                                .monitors
                                .get(&fp)
                                .and_then(|fs| fs.iter().find(|f| f.id == fence))
                                .map(|f| ui.model.fence_rect(f));
                            if let Some(r) = r {
                                ui.model.move_fence(&fp, &fence, r.0, r.1, true);
                            }
                        }
                    }
                    ui.persist(false);
                }
                ui.update_regions();
                ui.redraw(h);
                None
            }
            Interaction::FenceResize { fence, .. } => {
                if ui.snap_grid {
                    if let Some(fp) = ui.fingerprint_of(h) {
                        let r = ui
                            .model
                            .monitors
                            .get(&fp)
                            .and_then(|fs| fs.iter().find(|f| f.id == fence))
                            .map(|f| ui.model.fence_rect(f));
                        if let Some(r) = r {
                            ui.model.resize_fence(&fp, &fence, r, true);
                        }
                    }
                }
                // v1.2 传送门放大后补取新可视区图标（懒取）
                if ui.portal.contains_key(&fence) {
                    ui.fetch_portal_icons(&fence);
                }
                ui.persist(false);
                ui.update_regions();
                ui.redraw(h);
                None
            }
            Interaction::IconDrag { fence, ids, .. } => {
                let fp = ui.fingerprint_of(h)?;
                let ids: Vec<String> = ui.selection_items_for(Some(&fence), &ids)
                    .iter().map(|it| it.id.clone()).collect();
                if ids.is_empty() {
                    ui.prune_selection();
                    ui.update_regions();
                    ui.redraw(h);
                    return None;
                }
                // v1.2 传送门条目源：内部松手一律无操作（禁止归组/建栏）
                let portal_src = ids
                    .first()
                    .map(|id| ui.is_portal_item(id))
                    .unwrap_or(false);
                if portal_src {
                    ui.update_regions();
                    ui.redraw(h);
                    None
                } else if let Some((target, index)) = ui.drop_info(h, lx, ly, &ids) {
                    ui.model.assign_items(&fp, &ids, &target, Some(index));
                    ui.sel_fence = Some(target);
                    ui.selection = ids;
                    ui.persist(false);
                    ui.update_regions();
                    ui.redraw(h);
                    None
                } else {
                    // v1.2 落点在传送门栏上：非法落靶，不新建栏承接
                    let over_portal = match ui.hit_test(h, lx, ly) {
                        Hit::Titlebar(fid) | Hit::Body(fid) | Hit::Item(fid, _) => {
                            ui.portal_lookup(&fid).is_some()
                        }
                        _ => false,
                    };
                    if over_portal {
                        ui.update_regions();
                        ui.redraw(h);
                        return None;
                    }
                    if !ui.model.auto_arrange {
                        // 手动模式拖回裸桌面：明确落点才更新 Explorer 位置，绝不自动挪动。
                        if !ui.is_blank_drop_point_excluding(h, lx, ly, &ids) {
                            ui.update_regions(); ui.redraw_all(); return None;
                        }
                        let win = ui.win_by_hwnd(h)?;
                        let target = (win.spec.x + (lx * win.spec.scale) as i32, win.spec.y + (ly * win.spec.scale) as i32);
                        let origin = ids.first().and_then(|id| free_desktop::position(&ui.desktop, id)).unwrap_or(target);
                        let positions = ids.iter().map(|id| {
                            let point = free_desktop::position(&ui.desktop, id).unwrap_or(origin);
                            (id.clone(), target.0 + point.0 - origin.0, target.1 + point.1 - origin.1)
                        }).collect();
                        match ui.shell.position_desktop_items(positions) {
                            Ok(()) => {
                                ui.model.release_items(&ids);
                                ui.sel_fence = None;
                                ui.selection.clear();
                                ui.desktop_retries = 0;
                                ui.refresh_desktop();
                                ui.persist(false);
                            }
                            Err(error) => {
                                tracing::warn!(%error, "manual desktop move failed");
                            }
                        }
                        ui.update_regions(); ui.redraw_all(); return None;
                    }
                    // 空白处：新建栅栏承接
                    let id = ui.model.create_fence(
                        &fp,
                        (lx - 40.0, ly - 20.0, 320.0, 260.0),
                        ids.clone(),
                    );
                    ui.sel_fence = Some(id.clone());
                    ui.selection = ids;
                    ui.persist(false);
                    ui.update_regions();
                    ui.redraw(h);
                    Some(id)
                }
            }
            Interaction::Marquee { .. } | Interaction::CreateDrag { .. } => {
                ui.update_regions();
                ui.redraw(h);
                None
            }
            _ => {
                ui.update_regions();
                None
            }
        }
    })
    .flatten();
    if let Some(new_fence) = finish {
        begin_fence_rename(h, new_fence);
    }
}

fn on_wheel(ui: &mut Ui, h: isize, sx: i32, sy: i32, delta: f32) {
    let Some(win) = ui.win_by_hwnd(h) else { return };
    let lx = (sx - win.spec.x) as f32 / win.spec.scale;
    let ly = (sy - win.spec.y) as f32 / win.spec.scale;
    let fp = win.spec.fingerprint.clone();
    if let Hit::Item(fence_id, _) | Hit::Body(fence_id) = ui.hit_test(h, lx, ly) {
        let Some(f) = ui
            .model
            .monitors
            .get(&fp)
            .and_then(|fs| fs.iter().find(|f| f.id == fence_id))
        else {
            return;
        };
        let r = ui.model.fence_rect(f);
        let m = render::metrics_for_mode(r.2, ui.icon_logical, &f.view_mode);
        let is_portal = f.portal_path.is_some();
        let count = ui.display_items(f).len();
        let content = render::content_height_m(count, &m);
        let body_h = r.3 - render::TITLEBAR_H;
        let max_scroll = (content - body_h).max(0.0);
        let cur = *ui.scroll.get(&fence_id).unwrap_or(&0.0);
        let next = (cur - delta * 48.0).clamp(0.0, max_scroll);
        if (next - cur).abs() > 0.1 {
            ui.scroll.insert(fence_id.clone(), next);
            if is_portal {
                // 传送门滚动后补取新可视区图标（懒取）
                ui.fetch_portal_icons(&fence_id);
            }
            ui.redraw(h);
        }
    }
}

fn mouse_logical(hwnd: isize, lparam: LPARAM) -> (f32, f32) {
    let px = (lparam.0 & 0xFFFF) as i16 as f32;
    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    let scale = with_ui(|ui| ui.win_by_hwnd(hwnd).map(|w| w.spec.scale))
        .flatten()
        .unwrap_or(1.0);
    (px / scale, py / scale)
}

#[cfg(test)]
mod tests {
    use super::{DesktopItem, PortalState, PortalStatus};

    fn item(id: &str) -> DesktopItem {
        DesktopItem {
            id: id.into(), path: id.into(), display_name: id.into(),
            kind: "file".into(), ext: "txt".into(), is_broken: false, ..Default::default()
        }
    }

    #[test]
    fn folder_change_clears_old_items_and_rejects_the_previous_epoch() {
        let mut state = PortalState::new();
        let old = state.begin_refresh();
        state.finish_refresh(old, Some((vec![item("A/old")], 501))).unwrap();
        state.reset_contents();
        assert!(state.status == PortalStatus::Loading);
        assert!(state.items.is_empty() && state.visible_items().is_empty());
        assert_eq!(state.total, 0);
        // 即便在新请求发出前，切换目录也已经使旧结果无效。
        assert!(state.finish_refresh(old, Some((vec![item("A/late")], 1))).is_none());
        let current = state.begin_refresh();
        assert!(state.finish_refresh(old, None).is_none());
        assert!(state.in_flight);
        assert!(state.visible_items().is_empty());
        assert_eq!(state.finish_refresh(current, Some((vec![item("B/new")], 1))).unwrap(), ["B/new"]);
        assert_eq!(state.visible_items()[0].id, "B/new");
        assert!(!state.in_flight);
    }

    #[test]
    fn recreated_portal_cannot_accept_a_removed_instances_result() {
        let mut removed = PortalState::new();
        removed.reset_contents();
        let old = removed.begin_refresh();
        // 删除再撤销、转回普通栏再改目录，都会为相同栏 ID 新建 PortalState。
        let mut recreated = PortalState::new();
        recreated.reset_contents();
        let current = recreated.begin_refresh();
        assert_ne!(old, current);
        assert!(recreated.finish_refresh(old, Some((vec![item("old/path")], 1))).is_none());
        assert!(recreated.finish_refresh(old, None).is_none());
        assert!(recreated.in_flight && recreated.visible_items().is_empty());
        recreated.finish_refresh(current, Some((vec![item("new/path")], 1))).unwrap();
        assert_eq!(recreated.visible_items()[0].id, "new/path");
    }

    #[test]
    fn regular_refresh_keeps_ready_content_but_only_latest_result_commits() {
        let mut state = PortalState::new();
        let initial = state.begin_refresh();
        state.finish_refresh(initial, Some((vec![item("A")], 1))).unwrap();
        let first = state.begin_refresh();
        let latest = state.begin_refresh();
        assert_eq!(state.visible_items()[0].id, "A");
        assert!(state.finish_refresh(first, Some((vec![item("stale")], 1))).is_none());
        assert!(state.in_flight);
        assert_eq!(state.finish_refresh(latest, Some((vec![item("A"), item("B")], 2))).unwrap(), ["B"]);
        assert!(state.finish_refresh(first, None).is_none());
        assert!(state.status == PortalStatus::Ready);
        assert_eq!(state.visible_items().len(), 2);
    }

    #[test]
    fn unavailable_portal_has_no_actionable_items_and_can_recover() {
        let mut state = PortalState::new();
        let first = state.begin_refresh();
        state.finish_refresh(first, Some((vec![item("old")], 1))).unwrap();
        let missing = state.begin_refresh();
        state.finish_refresh(missing, None).unwrap();
        assert!(state.status == PortalStatus::Unavailable);
        assert!(state.items.is_empty() && state.visible_items().is_empty());
        assert_eq!(state.total, 0);
        let rescue = state.begin_refresh();
        assert!(state.in_flight && state.visible_items().is_empty());
        state.finish_refresh(rescue, Some((vec![item("restored")], 1))).unwrap();
        assert_eq!(state.visible_items()[0].id, "restored");
    }

    #[test]
    fn nonready_portal_never_exposes_even_residual_internal_items() {
        let mut state = PortalState::new();
        state.items.push(item("residual"));
        assert!(state.visible_items().is_empty());
        state.status = PortalStatus::Unavailable;
        assert!(state.visible_items().is_empty());
        state.status = PortalStatus::Ready;
        assert_eq!(state.visible_items()[0].id, "residual");
    }
}
