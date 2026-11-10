//! `FsBrowser` — QML singleton for the library folder tree (UI-11). Stateless; the logic is
//! in [`crate::fsbrowse`] (tested without Qt). Listing a folder is one `read_dir` — cheap
//! enough for the Qt thread because the tree loads one level at a time, on expand.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        type FsBrowser = super::FsBrowserRust;
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        /// `{"entries":[{name,path,is_dir,kind,loop}],"error":code,"detail":text}`
        #[qinvokable]
        fn list(self: &FsBrowser, dir: &QString, show_all: bool) -> QString;
        /// `file://` URL → local path.
        #[qinvokable]
        fn to_path(self: &FsBrowser, url: &QString) -> QString;
        #[qinvokable]
        fn is_dir(self: &FsBrowser, path: &QString) -> bool;
    }
}

use cxx_qt_lib::QString;

#[derive(Default)]
pub struct FsBrowserRust;

impl qobject::FsBrowser {
    pub fn list(&self, dir: &QString, show_all: bool) -> QString {
        QString::from(crate::fsbrowse::list_json(&String::from(dir), show_all))
    }

    pub fn to_path(&self, url: &QString) -> QString {
        QString::from(crate::fsbrowse::url_to_path(&String::from(url)))
    }

    pub fn is_dir(&self, path: &QString) -> bool {
        crate::fsbrowse::is_dir(&String::from(path))
    }
}
