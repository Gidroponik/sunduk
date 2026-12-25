//! The object that Explorer asks for its menu items.

use crate::items::{Item, Picture, items};
use crate::{Alive, guard, start};
use std::cell::RefCell;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, HINSTANCE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GdiFlush, HBITMAP, SelectObject,
};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{CF_HDROP, ReleaseStgMedium};
use windows::Win32::System::Registry::HKEY;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMF_DEFAULTONLY, CMINVOKECOMMANDINFO, DragQueryFileW, HDROP, IContextMenu, IContextMenu_Impl,
    IShellExtInit, IShellExtInit_Impl,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, DI_NORMAL, DestroyIcon, DestroyMenu, DrawIconEx, GetSystemMetrics, HICON,
    HMENU, IMAGE_ICON, InsertMenuItemW, LR_DEFAULTCOLOR, LoadImageW, MENUITEMINFOW, MF_SEPARATOR,
    MFT_SEPARATOR, MIIM_BITMAP, MIIM_FTYPE, MIIM_ID, MIIM_STRING, MIIM_SUBMENU, SM_CXSMICON,
};
use windows::core::{HRESULT, PCWSTR, PSTR, PWSTR, Ref, Result, implement};

#[implement(IShellExtInit, IContextMenu)]
pub struct Extension {
    files: RefCell<Vec<PathBuf>>,
    /// The arguments of each item, in the order of their numbers.
    commands: RefCell<Vec<Vec<OsString>>>,
    /// Menus do not own their pictures.
    pictures: RefCell<Vec<HBITMAP>>,
    _alive: Alive,
}

impl Extension {
    pub fn new() -> Self {
        Self {
            files: RefCell::default(),
            commands: RefCell::default(),
            pictures: RefCell::default(),
            _alive: Alive::new(),
        }
    }

    fn picture(&self, picture: Picture) -> Option<HBITMAP> {
        let bitmap = draw(picture)?;
        self.pictures.borrow_mut().push(bitmap);
        Some(bitmap)
    }

    /// Fills the submenu and returns how many numbers it has taken.
    fn fill(&self, menu: HMENU, items: Vec<Item>, first_id: u32, last_id: u32) -> Result<u32> {
        let mut commands = Vec::new();
        for (position, item) in items.into_iter().enumerate() {
            let position = position as u32;
            if item.is_line() {
                insert_line(menu, position)?;
                continue;
            }
            let id = first_id + commands.len() as u32;
            if id > last_id {
                break;
            }
            insert(menu, position, &item.label, self.picture(item.picture), Target::Command(id))?;
            commands.push(item.args);
        }
        let count = commands.len() as u32;
        *self.commands.borrow_mut() = commands;
        Ok(count)
    }
}

impl Drop for Extension {
    fn drop(&mut self) {
        for bitmap in self.pictures.get_mut().drain(..) {
            // SAFETY: made by `draw`, and the menu is gone together with this object.
            let _ = unsafe { DeleteObject(bitmap.into()) };
        }
    }
}

impl IShellExtInit_Impl for Extension_Impl {
    /// Explorer tells which files were clicked.
    fn Initialize(
        &self,
        _folder: *const ITEMIDLIST,
        data: Ref<IDataObject>,
        _class: HKEY,
    ) -> Result<()> {
        guard(|| {
            *self.files.borrow_mut() = dropped_files(data.ok()?)?;
            Ok(())
        })
    }
}

impl IContextMenu_Impl for Extension_Impl {
    fn QueryContextMenu(
        &self,
        menu: HMENU,
        position: u32,
        first_id: u32,
        last_id: u32,
        flags: u32,
    ) -> HRESULT {
        let added = guard(|| {
            // This is a double click, which only looks for the default item.
            if flags & CMF_DEFAULTONLY != 0 {
                return Ok(0);
            }
            let list = items(&self.files.borrow(), start::is_russian(), start::has_rar());
            if list.is_empty() {
                return Ok(0);
            }
            // SAFETY: the submenu is destroyed here unless the menu of Explorer has taken it.
            let submenu = unsafe { CreatePopupMenu()? };
            let filled = self.fill(submenu, list, first_id, last_id).and_then(|count| {
                let picture = self.picture(Picture::App);
                insert(menu, position, "Sunduk", picture, Target::Submenu(submenu))?;
                Ok(count)
            });
            if filled.is_err() {
                let _ = unsafe { DestroyMenu(submenu) };
            }
            filled
        });
        match added {
            // A success code carries the number of the items.
            Ok(count) => HRESULT(count as i32),
            Err(error) => error.code(),
        }
    }

    fn InvokeCommand(&self, info: *const CMINVOKECOMMANDINFO) -> Result<()> {
        guard(|| {
            // SAFETY: Explorer passes a valid structure or nothing.
            let info = unsafe { info.as_ref() }.ok_or(E_INVALIDARG)?;
            let number = info.lpVerb.0 as usize;
            // Anything above 16 bits is a pointer to the name of a command, and ours have none.
            let commands = self.commands.borrow();
            let args = commands.get(number).filter(|_| number <= 0xFFFF).ok_or(E_INVALIDARG)?;
            start::program(args, &self.files.borrow())
        })
    }

    fn GetCommandString(
        &self,
        _: usize,
        _: u32,
        _: *const u32,
        _: PSTR,
        _: u32,
    ) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

fn dropped_files(data: &IDataObject) -> Result<Vec<PathBuf>> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: the medium is asked for as global memory with a list of files, and released once.
    unsafe {
        let mut medium = data.GetData(&format)?;
        let list = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(list, u32::MAX, None);
        let files = (0..count).map(|index| {
            let length = DragQueryFileW(list, index, None) as usize;
            let mut path = vec![0; length + 1];
            DragQueryFileW(list, index, Some(&mut path));
            PathBuf::from(OsString::from_wide(&path[..length]))
        });
        let files = files.collect();
        ReleaseStgMedium(&mut medium);
        Ok(files)
    }
}

enum Target {
    Command(u32),
    Submenu(HMENU),
}

fn insert(
    menu: HMENU,
    position: u32,
    label: &str,
    picture: Option<HBITMAP>,
    target: Target,
) -> Result<()> {
    // A single "&" would underline the next letter.
    let mut label: Vec<u16> = label.replace('&', "&&").encode_utf16().chain(Some(0)).collect();
    let mut item = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_STRING,
        dwTypeData: PWSTR(label.as_mut_ptr()),
        ..Default::default()
    };
    if let Some(picture) = picture {
        item.fMask |= MIIM_BITMAP;
        item.hbmpItem = picture;
    }
    match target {
        Target::Command(id) => {
            item.fMask |= MIIM_ID;
            item.wID = id;
        }
        Target::Submenu(submenu) => {
            item.fMask |= MIIM_SUBMENU;
            item.hSubMenu = submenu;
        }
    }
    // SAFETY: Windows copies the label.
    unsafe { InsertMenuItemW(menu, position, true, &item) }
}

fn insert_line(menu: HMENU, position: u32) -> Result<()> {
    let item = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_FTYPE,
        fType: MFT_SEPARATOR,
        ..Default::default()
    };
    const { assert!(MF_SEPARATOR.0 == MFT_SEPARATOR.0) };
    // SAFETY: the structure is complete for a line.
    unsafe { InsertMenuItemW(menu, position, true, &item) }
}

/// Draws an icon of this library as a bitmap with transparency, which is what menus take.
fn draw(picture: Picture) -> Option<HBITMAP> {
    // SAFETY: everything that is made here is freed here, except the bitmap that is returned.
    unsafe {
        let size = GetSystemMetrics(SM_CXSMICON);
        let module = HINSTANCE(start::module()?.0);
        let name = PCWSTR(picture as usize as *const u16);
        let icon = LoadImageW(Some(module), name, IMAGE_ICON, size, size, LR_DEFAULTCOLOR).ok()?;
        let icon = HICON(icon.0);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        if let Some(bitmap) = bitmap {
            let canvas = CreateCompatibleDC(None);
            let before = SelectObject(canvas, bitmap.into());
            let _ = DrawIconEx(canvas, 0, 0, icon, size, size, 0, None, DI_NORMAL);
            SelectObject(canvas, before);
            let _ = GdiFlush();
            let _ = DeleteDC(canvas);
        }
        let _ = DestroyIcon(icon);
        bitmap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CLASS_ID, DllCanUnloadNow, DllGetClassObject};
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::Graphics::Gdi::{GetDIBits, GetDC, ReleaseDC};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, IClassFactory};
    use windows::Win32::UI::Shell::{
        BHID_DataObject, IShellItem, IShellItemArray, SHCreateItemFromParsingName,
        SHCreateShellItemArrayFromShellItem,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenuItemCount, GetMenuItemInfoW, GetSubMenu,
    };
    use windows::core::{HSTRING, Interface};

    fn label(menu: HMENU, position: u32) -> (String, HBITMAP) {
        let mut text = [0u16; 200];
        let mut item = MENUITEMINFOW {
            cbSize: size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_STRING | MIIM_BITMAP,
            dwTypeData: PWSTR(text.as_mut_ptr()),
            cch: text.len() as u32,
            ..Default::default()
        };
        unsafe { GetMenuItemInfoW(menu, position, true, &mut item).unwrap() };
        (String::from_utf16_lossy(&text[..item.cch as usize]), item.hbmpItem)
    }

    /// Goes the way of Explorer: class, object, files, menu.
    #[test]
    fn explorer_gets_a_menu_for_a_real_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("R&D план.zip");
        std::fs::write(&file, "").unwrap();
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap();
            let mut factory = std::ptr::null_mut();
            let wrong = DllGetClassObject(&IContextMenu::IID, &IClassFactory::IID, &mut factory);
            assert!(wrong.is_err() && factory.is_null());
            DllGetClassObject(&CLASS_ID, &IClassFactory::IID, &mut factory).unwrap();
            let factory = IClassFactory::from_raw(factory);
            let extension: IShellExtInit = factory.CreateInstance(None).unwrap();

            let item: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(file.as_path()), None).unwrap();
            let items: IShellItemArray = SHCreateShellItemArrayFromShellItem(&item).unwrap();
            let data: IDataObject = items.BindToHandler(None, &BHID_DataObject).unwrap();
            extension.Initialize(None, &data, None).unwrap();

            let commands: IContextMenu = extension.cast().unwrap();
            let menu = CreatePopupMenu().unwrap();
            assert_eq!(commands.QueryContextMenu(menu, 0, 100, 200, CMF_DEFAULTONLY).0, 0);
            let added = commands.QueryContextMenu(menu, 0, 100, 200, 0).0;
            assert_eq!(GetMenuItemCount(Some(menu)), 1);
            assert_eq!(label(menu, 0).0, "Sunduk");

            let submenu = GetSubMenu(menu, 0);
            // One of the rows is a line.
            assert_eq!(GetMenuItemCount(Some(submenu)), added + 1);
            let labels: Vec<_> = (0..=added as u32).map(|at| label(submenu, at)).collect();
            assert!(labels.iter().any(|(text, _)| text.contains("R&&D план.zip")), "{labels:?}");
            assert!(labels.iter().any(|(text, _)| text.contains("\"R&&D план\\\"")), "{labels:?}");
            for (text, picture) in &labels {
                assert_eq!(picture.is_invalid(), text.is_empty(), "{text}");
            }
            assert!(opaque_pixels(labels[0].1) > 40, "the icon is empty");

            // A number that is not in the menu, and a name instead of a number.
            for verb in [500usize, c"open".as_ptr() as usize] {
                let info = CMINVOKECOMMANDINFO {
                    cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                    lpVerb: windows::core::PCSTR(verb as *const u8),
                    ..Default::default()
                };
                assert!(commands.InvokeCommand(&info).is_err());
            }
            DestroyMenu(menu).unwrap();
            assert!(DllCanUnloadNow() == windows::Win32::Foundation::S_FALSE);
            drop((commands, extension, factory));
            assert_eq!(DllCanUnloadNow(), S_OK);
        }
    }

    fn opaque_pixels(bitmap: HBITMAP) -> usize {
        unsafe {
            let size = GetSystemMetrics(SM_CXSMICON);
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = size;
            info.bmiHeader.biHeight = -size;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut pixels = vec![0u32; (size * size) as usize];
            let screen = GetDC(None);
            let bits = Some(pixels.as_mut_ptr().cast());
            GetDIBits(screen, bitmap, 0, size as u32, bits, &mut info, DIB_RGB_COLORS);
            ReleaseDC(None, screen);
            pixels.iter().filter(|pixel| *pixel >> 24 == 255).count()
        }
    }
}
