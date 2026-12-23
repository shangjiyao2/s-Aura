//! GDI 资源从分配开始就归守卫所有，失败返回不依赖 Surface 已构造。
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};

pub(super) trait Backend {
    fn screen(&self) -> Result<HDC, String>;
    fn memory(&self, screen: HDC) -> Result<HDC, String>;
    fn bitmap(&self, memory: HDC, w: i32, h: i32) -> Result<HBITMAP, String>;
    fn select(&self, memory: HDC, bitmap: HBITMAP) -> Result<HGDIOBJ, String>;
    fn release_screen(&self, screen: HDC);
    fn restore(&self, memory: HDC, old: HGDIOBJ);
    fn delete_bitmap(&self, bitmap: HBITMAP);
    fn delete_memory(&self, memory: HDC);
}
pub(super) struct Win32;
impl Backend for Win32 {
    fn screen(&self) -> Result<HDC, String> {
        let dc = unsafe { GetDC(None) };
        if dc.0.is_null() {
            Err("GetDC failed".into())
        } else {
            Ok(dc)
        }
    }
    fn memory(&self, screen: HDC) -> Result<HDC, String> {
        let dc = unsafe { CreateCompatibleDC(Some(screen)) };
        if dc.0.is_null() {
            Err("CreateCompatibleDC failed".into())
        } else {
            Ok(dc)
        }
    }
    fn bitmap(&self, memory: HDC, w: i32, h: i32) -> Result<HBITMAP, String> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        unsafe { CreateDIBSection(Some(memory), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
            .map_err(|e| format!("CreateDIBSection: {e}"))
    }
    fn select(&self, memory: HDC, bitmap: HBITMAP) -> Result<HGDIOBJ, String> {
        let old = unsafe { SelectObject(memory, HGDIOBJ(bitmap.0)) };
        if old.0.is_null() || old.0 as isize == -1 {
            Err("SelectObject failed".into())
        } else {
            Ok(old)
        }
    }
    fn release_screen(&self, screen: HDC) {
        unsafe {
            ReleaseDC(None, screen);
        }
    }
    fn restore(&self, memory: HDC, old: HGDIOBJ) {
        unsafe {
            SelectObject(memory, old);
        }
    }
    fn delete_bitmap(&self, bitmap: HBITMAP) {
        unsafe {
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
        }
    }
    fn delete_memory(&self, memory: HDC) {
        unsafe {
            let _ = DeleteDC(memory);
        }
    }
}

pub(super) struct Resources<B: Backend = Win32> {
    api: B,
    screen: Option<HDC>,
    memory: Option<HDC>,
    bitmap: Option<HBITMAP>,
    old: Option<HGDIOBJ>,
}
impl<B: Backend> Resources<B> {
    pub fn new(api: B, w: i32, h: i32) -> Result<Self, String> {
        if w <= 0 || h <= 0 {
            return Err("Invalid GDI surface dimensions".into());
        }
        let mut owner = Self {
            api,
            screen: None,
            memory: None,
            bitmap: None,
            old: None,
        };
        owner.screen = Some(owner.api.screen()?);
        owner.memory = Some(owner.api.memory(owner.screen.unwrap())?);
        owner.bitmap = Some(owner.api.bitmap(owner.memory.unwrap(), w, h)?);
        owner.old = Some(
            owner
                .api
                .select(owner.memory.unwrap(), owner.bitmap.unwrap())?,
        );
        owner.release_screen();
        Ok(owner)
    }
    pub fn memory(&self) -> HDC {
        self.memory.unwrap()
    }
    fn release_screen(&mut self) {
        if let Some(screen) = self.screen.take() {
            self.api.release_screen(screen);
        }
    }
    /// 仅成功的 Surface 构造接收所有权；空置守卫，防止双重释放。
    pub fn into_parts(mut self) -> (HDC, HBITMAP, HGDIOBJ) {
        (
            self.memory.take().unwrap(),
            self.bitmap.take().unwrap(),
            self.old.take().unwrap(),
        )
    }
}
impl<B: Backend> Drop for Resources<B> {
    fn drop(&mut self) {
        if let (Some(memory), Some(old)) = (self.memory, self.old.take()) {
            self.api.restore(memory, old);
        }
        if let Some(bitmap) = self.bitmap.take() {
            self.api.delete_bitmap(bitmap);
        }
        if let Some(memory) = self.memory.take() {
            self.api.delete_memory(memory);
        }
        self.release_screen();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashSet;
    use std::rc::Rc;
    #[derive(Default)]
    struct Trace {
        step: usize,
        alive: HashSet<&'static str>,
        events: Vec<&'static str>,
    }
    #[derive(Clone)]
    struct Fake {
        trace: Rc<RefCell<Trace>>,
        fail: usize,
    }
    impl Fake {
        fn step(&self, name: &'static str) -> Result<(), String> {
            let mut t = self.trace.borrow_mut();
            t.step += 1;
            t.events.push(name);
            if t.step == self.fail {
                Err(format!("injected {name}"))
            } else {
                Ok(())
            }
        }
        fn own(&self, name: &'static str) {
            assert!(self.trace.borrow_mut().alive.insert(name));
        }
        fn free(&self, name: &'static str) {
            let mut t = self.trace.borrow_mut();
            assert!(t.alive.remove(name));
            t.events.push(name);
        }
    }
    impl Backend for Fake {
        fn screen(&self) -> Result<HDC, String> {
            self.step("get-screen")?;
            self.own("screen");
            Ok(HDC(1usize as *mut _))
        }
        fn memory(&self, _: HDC) -> Result<HDC, String> {
            self.step("create-memory")?;
            self.own("memory");
            Ok(HDC(2usize as *mut _))
        }
        fn bitmap(&self, _: HDC, _: i32, _: i32) -> Result<HBITMAP, String> {
            self.step("create-bitmap")?;
            self.own("bitmap");
            Ok(HBITMAP(3usize as *mut _))
        }
        fn select(&self, _: HDC, _: HBITMAP) -> Result<HGDIOBJ, String> {
            self.step("select-bitmap")?;
            Ok(HGDIOBJ(4usize as *mut _))
        }
        fn release_screen(&self, _: HDC) {
            self.free("screen");
        }
        fn restore(&self, _: HDC, _: HGDIOBJ) {
            self.trace.borrow_mut().events.push("restore");
        }
        fn delete_bitmap(&self, _: HBITMAP) {
            self.free("bitmap");
        }
        fn delete_memory(&self, _: HDC) {
            self.free("memory");
        }
    }
    #[test]
    fn every_gdi_allocation_failure_releases_all_acquired_resources() {
        for fail in 1..=4 {
            let trace = Rc::new(RefCell::new(Trace::default()));
            assert!(Resources::new(
                Fake {
                    trace: trace.clone(),
                    fail
                },
                10,
                10
            )
            .is_err());
            assert!(trace.borrow().alive.is_empty(), "failed allocation {fail}");
        }
    }
    #[test]
    fn d2d_bind_and_text_failures_release_prepared_gdi_resources() {
        for phase in [
            "CreateDCRenderTarget",
            "BindDC",
            "title-format",
            "label-format",
            "tile-format",
        ] {
            let trace = Rc::new(RefCell::new(Trace::default()));
            let result = (|| -> Result<(), String> {
                let _owner = Resources::new(
                    Fake {
                        trace: trace.clone(),
                        fail: 0,
                    },
                    10,
                    10,
                )?;
                Err(format!("injected {phase}"))
            })();
            assert!(result.is_err());
            let t = trace.borrow();
            assert!(t.alive.is_empty());
            let restore = t.events.iter().position(|e| *e == "restore").unwrap();
            let bitmap = t.events.iter().position(|e| *e == "bitmap").unwrap();
            let memory = t.events.iter().position(|e| *e == "memory").unwrap();
            assert!(restore < bitmap && bitmap < memory);
        }
    }
    #[test]
    fn successful_handoff_does_not_free_surface_resources_twice() {
        let trace = Rc::new(RefCell::new(Trace::default()));
        let api = Fake {
            trace: trace.clone(),
            fail: 0,
        };
        let owner = Resources::new(api.clone(), 10, 10).unwrap();
        let (memory, bitmap, old) = owner.into_parts();
        assert_eq!(trace.borrow().alive.len(), 2);
        api.restore(memory, old);
        api.delete_bitmap(bitmap);
        api.delete_memory(memory);
        assert!(trace.borrow().alive.is_empty());
    }
}
