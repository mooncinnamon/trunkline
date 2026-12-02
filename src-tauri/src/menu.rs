//! The macOS menu bar. App items are sent to the frontend as
//! [`MenuCommand`] events; Edit, Window and Quit items are native, so
//! copy/paste/undo work in every text field.

use serde::Serialize;
use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Runtime};
use tauri_specta::Event;

/// A menu item was chosen. `id` is one of the ids in [`build`].
#[derive(Clone, Serialize, specta::Type, tauri_specta::Event)]
#[serde(rename_all = "camelCase")]
pub struct MenuCommand {
    pub id: String,
}

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let item = |id: &str, text: &str, accel: Option<&str>| {
        let b = MenuItemBuilder::with_id(id, text);
        match accel {
            Some(a) => b.accelerator(a).build(app),
            None => b.build(app),
        }
    };

    let app_menu = SubmenuBuilder::new(app, "Trunkline")
        .about_with_text("Trunkline 정보", None)
        .item(&item("check-updates", "업데이트 확인…", None)?)
        .separator()
        .item(&item("settings", "설정…", Some("CmdOrCtrl+,"))?)
        .separator()
        .services_with_text("서비스")
        .separator()
        .hide_with_text("Trunkline 가리기")
        .hide_others_with_text("기타 가리기")
        .show_all_with_text("모두 보기")
        .separator()
        .quit_with_text("Trunkline 종료")
        .build()?;

    let file = SubmenuBuilder::new(app, "파일")
        .item(&item("checkout", "체크아웃…", Some("CmdOrCtrl+N"))?)
        .item(&item("open", "워킹카피 열기…", Some("CmdOrCtrl+O"))?)
        .item(&item("repositories", "저장소 목록", Some("CmdOrCtrl+Shift+L"))?)
        .separator()
        .close_window_with_text("윈도우 닫기")
        .build()?;

    let edit = SubmenuBuilder::new(app, "편집")
        .undo_with_text("실행 취소")
        .redo_with_text("실행 복귀")
        .separator()
        .cut_with_text("오려두기")
        .copy_with_text("복사하기")
        .paste_with_text("붙이기")
        .select_all_with_text("전체 선택")
        .build()?;

    let view = SubmenuBuilder::new(app, "보기")
        .item(&item("view-status", "File Status", Some("CmdOrCtrl+1"))?)
        .item(&item("view-history", "History", Some("CmdOrCtrl+2"))?)
        .separator()
        .item(&item("toggle-blame", "Diff / Blame 전환", Some("CmdOrCtrl+B"))?)
        .item(&item("toggle-diff-mode", "통합 / 나란히 diff 전환", Some("CmdOrCtrl+Shift+D"))?)
        .item(&item("refresh", "새로고침", Some("CmdOrCtrl+R"))?)
        .separator()
        .fullscreen_with_text("전체 화면")
        .build()?;

    let repo = SubmenuBuilder::new(app, "저장소")
        .item(&item("update", "Update", Some("CmdOrCtrl+Shift+U"))?)
        .item(&item("check-remote", "Check Remote", Some("CmdOrCtrl+Shift+R"))?)
        .item(&item("commit", "커밋 메시지 쓰기", Some("CmdOrCtrl+Shift+C"))?)
        .separator()
        .item(&item("add", "추가", None)?)
        .item(&item("ignore", "무시 (이름)", None)?)
        .item(&item("ignore-ext", "무시 (같은 확장자 모두)", None)?)
        .item(&item("rename", "이름 바꾸기 / 이동…", Some("CmdOrCtrl+Shift+M"))?)
        .item(&item("repair-move", "이동으로 표시 (Finder에서 바꾼 이름)", None)?)
        .item(&item("changelist", "변경 목록으로 이동…", None)?)
        .item(&item("revert", "되돌리기…", None)?)
        .item(&item("delete", "휴지통으로 이동…", None)?)
        .item(&item("cleanup", "Cleanup", None)?)
        .separator()
        .item(&item("branch", "브랜치 / 태그 만들기…", None)?)
        .item(&item("delete-branch", "브랜치 / 태그 삭제…", None)?)
        .item(&item("merge", "병합…", None)?)
        .build()?;

    let window = SubmenuBuilder::new(app, "윈도우")
        .minimize_with_text("최소화")
        .maximize_with_text("확대/축소")
        .build()?;

    MenuBuilder::new(app).items(&[&app_menu, &file, &edit, &view, &repo, &window]).build()
}

/// Forwards app menu items to the frontend.
pub fn forward_events<R: Runtime>(app: &AppHandle<R>) {
    app.on_menu_event(|app, event| {
        let _ = MenuCommand { id: event.id().as_ref().to_owned() }.emit(app);
    });
}
