#![windows_subsystem = "windows"]
//! 隔离手势应用测试：创建可切换窗口，记录启动，不运行用户程序。
use std::{ffi::c_void, io::Write};
type Hwnd = *mut c_void;
type Proc = unsafe extern "system" fn(Hwnd,u32,usize,isize)->isize;
#[repr(C)] struct Class {style:u32,proc:Option<Proc>,class_extra:i32,window_extra:i32,instance:Hwnd,icon:Hwnd,cursor:Hwnd,brush:Hwnd,menu:*const u16,name:*const u16}
#[repr(C)] #[derive(Default)] struct Point{x:i32,y:i32}
#[repr(C)] #[derive(Default)] struct Msg{hwnd:Hwnd,message:u32,wparam:usize,lparam:isize,time:u32,point:Point,private:u32}
#[link(name="user32")] extern "system" {
    fn RegisterClassW(class:*const Class)->u16;
    fn CreateWindowExW(ex:u32,class:*const u16,title:*const u16,style:u32,x:i32,y:i32,w:i32,h:i32,parent:Hwnd,menu:Hwnd,instance:Hwnd,data:Hwnd)->Hwnd;
    fn DefWindowProcW(hwnd:Hwnd,msg:u32,wparam:usize,lparam:isize)->isize;
    fn DestroyWindow(hwnd:Hwnd)->i32;
    fn ShowWindow(hwnd:Hwnd,show:i32)->i32;
    fn PostQuitMessage(code:i32);
    fn PeekMessageW(msg:*mut Msg,hwnd:Hwnd,min:u32,max:u32,remove:u32)->i32;
    fn TranslateMessage(msg:*const Msg)->i32;
    fn DispatchMessageW(msg:*const Msg)->isize;
}
#[link(name="kernel32")] extern "system" { fn GetModuleHandleW(name:*const u16)->Hwnd; }
unsafe extern "system" fn window_proc(hwnd:Hwnd,msg:u32,wparam:usize,lparam:isize)->isize {
    match msg {0x10=>{DestroyWindow(hwnd);0},0x02=>{PostQuitMessage(0);0},_=>DefWindowProcW(hwnd,msg,wparam,lparam)}
}
fn wide(value:&str)->Vec<u16>{value.encode_utf16().chain(Some(0)).collect()}
fn main(){
    let receipt=std::path::PathBuf::from(std::env::var("SAURA_LAUNCHER_SMOKE_MARKER").unwrap());
    let quit=receipt.with_extension("quit");
    let name=wide("sAuraGestureApplicationFixture"); let title=wide("s-Aura isolated gesture application");
    unsafe {
        let instance=GetModuleHandleW(std::ptr::null());
        let class=Class{style:0,proc:Some(window_proc),class_extra:0,window_extra:0,instance,icon:std::ptr::null_mut(),cursor:std::ptr::null_mut(),brush:std::ptr::null_mut(),menu:std::ptr::null(),name:name.as_ptr()};
        assert_ne!(RegisterClassW(&class),0);
        let hwnd=CreateWindowExW(0,name.as_ptr(),title.as_ptr(),0x00cf0000,400,140,380,240,std::ptr::null_mut(),std::ptr::null_mut(),instance,std::ptr::null_mut());
        assert!(!hwnd.is_null()); ShowWindow(hwnd,4);
        let mut file=std::fs::OpenOptions::new().create(true).append(true).open(&receipt).unwrap();
        writeln!(file,"launch={}\nwindow={}\nargs={:?}\ncwd={}",std::process::id(),hwnd as usize,std::env::args().skip(1).collect::<Vec<_>>(),std::env::current_dir().unwrap().display()).unwrap();
        let mut msg=Msg::default();
        loop{
            while PeekMessageW(&mut msg,std::ptr::null_mut(),0,0,1)!=0{
                if msg.message==0x12{return;} TranslateMessage(&msg); DispatchMessageW(&msg);
            }
            if quit.exists(){DestroyWindow(hwnd);return;}
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
