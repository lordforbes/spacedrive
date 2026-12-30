//! The shell's explorer over the session's live, paged daemon listing.
//! Sidebar, breadcrumbs, history, sorting and search share that one session.
//! No filesystem listing runs on the UI thread.

use crate::grid::{GridEvent, GridView};
use crate::list::{ListEvent, ListView};
use crate::search::{CloseSearch, SearchResults};
use crate::KEY_CONTEXT;
use gpui::{
	div, px, App, AppContext as _, Context, Entity, FocusHandle, Focusable,
	InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Render,
	StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window,
};
use sd_native_model::adapters::dir::{on_daemon, DaemonRuntime, DirSource};
use sd_native_model::{
	ExplorerMode, ExplorerSession, RowId, RowSource as _, Selection, ViewMode, WindowCx,
};
use sd_native_services::wire::{CloudOpenOutput, SdPath};
use sd_native_theme::ActiveTheme as _;

struct Shown {
	source: Entity<DirSource>,
	list: Entity<ListView<DirSource>>,
	grid: Entity<GridView<DirSource>>,
	_list_events: Subscription,
	_grid_events: Subscription,
	_source: Subscription,
}

pub struct ExplorerPane {
	session: Entity<ExplorerSession>,
	search: Entity<SearchResults>,
	focus: FocusHandle,
	focused_once: bool,
	selection: Entity<Selection>,
	shown: Option<Shown>,
	open_error: Option<String>,
	open_library: Option<uuid::Uuid>,
	open_client: Option<std::sync::Arc<dyn sd_native_services::ExplorerClient>>,
	_open: Option<Task<()>>,
	_session: Subscription,
}

impl ExplorerPane {
	pub fn build(session: Entity<ExplorerSession>, cx: &mut App) -> Entity<Self> {
		let search = SearchResults::build(session.clone(), cx);
		cx.new(|cx| {
			let subscription = cx.observe(&session, |this: &mut Self, _, cx| this.sync(cx));
			let selection = cx.new(|_| Selection::default());
			let mut pane = Self {
				session,
				search,
				focus: cx.focus_handle(),
				focused_once: false,
				selection,
				shown: None,
				open_error: None,
				open_library: None,
				open_client: None,
				_open: None,
				_session: subscription,
			};
			pane.sync(cx);
			pane
		})
	}

	fn sync(&mut self, cx: &mut Context<Self>) {
		let source = self.session.read(cx).source().cloned();
		if self.shown.as_ref().map(|shown| &shown.source) == source.as_ref() {
			if let Some(shown) = &self.shown {
				let sort = self.session.read(cx).sort;
				shown.list.update(cx, |list, cx| list.set_sort(sort, cx));
			}
			cx.notify();
			return;
		}
		self.open_error = None;
		self._open = None;
		self.shown = source.map(|source| {
			self.selection.update(cx, |selection, cx| {
				selection.clear();
				cx.notify();
			});
			let list = cx.new(|cx| ListView::new(source.clone(), self.selection.clone(), cx));
			let sort = self.session.read(cx).sort;
			list.update(cx, |list, cx| list.set_sort(sort, cx));
			let grid = cx.new(|cx| {
				GridView::new(
					source.clone(),
					self.session.clone(),
					self.selection.clone(),
					cx,
				)
			});
			let list_events =
				cx.subscribe(
					&list,
					|this: &mut Self, _, event: &ListEvent, cx| match event {
						ListEvent::Sort(sort) => this
							.session
							.update(cx, |session, cx| session.set_sort(*sort, cx)),
						ListEvent::Open(id) => this.open(*id, cx),
						ListEvent::ContextMenu { .. } => {}
					},
				);
			let grid_events = cx.subscribe(&grid, |this: &mut Self, _, event: &GridEvent, cx| {
				let GridEvent::OpenFile(path) = event;
				this.open_file(path.clone(), cx);
			});
			let source_subscription = cx.observe(&source, |this: &mut Self, _, cx| {
				if let Some(shown) = &this.shown {
					this.selection.update(cx, |selection, cx| {
						selection.retain_present(shown.source.read(cx));
						cx.notify();
					});
				}
				cx.notify();
			});
			Shown {
				source,
				list,
				grid,
				_list_events: list_events,
				_grid_events: grid_events,
				_source: source_subscription,
			}
		});
		cx.notify();
	}

	fn open(&mut self, id: RowId, cx: &mut Context<Self>) {
		let Some(shown) = &self.shown else {
			return;
		};
		let source = shown.source.read(cx);
		let Some(row) = source.locate(id).and_then(|at| source.row(at)) else {
			return;
		};
		let (path, is_dir, name) = (row.sd_path.clone(), row.is_dir, row.name.to_string());
		if is_dir {
			self.session.update(cx, |session, cx| {
				session.remember_cloud_label(&path, name);
				session.navigate(ExplorerMode::Browse(path), cx)
			});
		} else {
			self.open_file(path, cx);
		}
	}

	fn open_file(&mut self, path: SdPath, cx: &mut Context<Self>) {
		let Some(client) = self.open_client.clone() else {
			return;
		};
		let runtime = cx.try_global::<DaemonRuntime>().cloned();
		let library = self.open_library;
		self.open_error = None;
		self._open = Some(cx.spawn(async move |this, cx| {
			let answer = on_daemon(runtime, async move {
				if let (SdPath::Cloud { .. }, Some(library)) = (&path, library) {
					client.cloud_open(library, path).await
				} else {
					client
						.local_path(path)
						.await
						.map(|path| CloudOpenOutput::Local { path })
				}
			})
			.await;
			let _ = this.update(cx, |this, cx| {
				match answer {
					Some(Ok(CloudOpenOutput::Local { path })) => cx.open_with_system(&path),
					Some(Ok(CloudOpenOutput::Web { url })) => cx.open_url(&url),
					Some(Err(error)) => {
						this.open_error = Some(format!("Could not open file: {error}"))
					}
					None => this.open_error = Some("File service stopped. Please retry.".into()),
				}
				cx.notify();
			});
		}));
	}
}

impl Focusable for ExplorerPane {
	fn focus_handle(&self, _cx: &App) -> FocusHandle {
		self.focus.clone()
	}
}

impl Render for ExplorerPane {
	fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
		if !self.focused_once {
			self.focused_once = true;
			window.focus(&self.focus, cx);
		}
		self.open_library = WindowCx::get(window, cx).and_then(|context| context.library_id);
		self.open_client = WindowCx::get(window, cx)
			.filter(|w| w.library_id.is_some())
			.map(|w| w.clients.explorer.clone());
		let theme = cx.theme();
		let body = if self.session.read(cx).is_searching() {
			self.search.clone().into_any_element()
		} else if let Some(shown) = &self.shown {
			let source = shown.source.read(cx);
			let listing = source.listing();
			if let Some(error) = listing.error() {
				let error = error.to_owned();
				div()
					.p(px(20.0))
					.flex()
					.flex_col()
					.gap(px(12.0))
					.child(format!("Unable to read this folder: {error}"))
					.child(
						div()
							.id("retry-folder")
							.cursor_pointer()
							.text_color(theme.accent)
							.on_click(cx.listener(|this, _, _, cx| {
								if let Some(shown) = &this.shown {
									shown.source.update(cx, |source, cx| source.reload(cx));
								}
							}))
							.child("Retry"),
					)
					.into_any_element()
			} else if listing.awaiting_permission() {
				div().p(px(20.0)).child("macOS has not granted access to this folder. Allow access in System Settings, then retry.").into_any_element()
			} else if listing.is_loading() && source.is_empty() {
				div()
					.p(px(20.0))
					.child("Loading folder…")
					.into_any_element()
			} else if source.is_empty() {
				div()
					.p(px(20.0))
					.child("No indexed items in this folder.")
					.into_any_element()
			} else if self.session.read(cx).view_mode == ViewMode::Grid {
				shown.grid.clone().into_any_element()
			} else {
				shown.list.clone().into_any_element()
			}
		} else {
			div()
				.p(px(20.0))
				.child("Connecting to the library…")
				.into_any_element()
		};
		div()
			.key_context(KEY_CONTEXT)
			.track_focus(&self.focus)
			.on_action(cx.listener(|this, _: &CloseSearch, _, cx| {
				this.session
					.update(cx, |session, cx| session.close_search(cx));
			}))
			.on_mouse_down(
				MouseButton::Left,
				cx.listener(|this, _, window, cx| {
					if !this.focus.contains_focused(window, cx) {
						window.focus(&this.focus, cx);
					}
				}),
			)
			.size_full()
			.bg(theme.app)
			.flex()
			.flex_col()
			.text_color(theme.ink)
			.children(self.open_error.as_ref().map(|message| {
				div()
					.p(px(10.0))
					.text_color(theme.status_error)
					.child(message.clone())
			}))
			.child(div().flex_1().min_h_0().child(body))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use gpui::TestAppContext;
	use sd_native_model::{adapters::dir::Paging, session::SessionLink};
	use sd_native_services::memory::{file, local, MemoryClient};
	use sd_native_services::wire::{EntryKind, LibraryInfo};
	use std::sync::Arc;

	#[gpui::test]
	fn pane_follows_source_navigation_and_releases_a_closed_library(cx: &mut TestAppContext) {
		cx.update(|cx| {
			let executor = cx.background_executor().clone();
			cx.set_global(DaemonRuntime(Arc::new(move |call| {
				executor.spawn(call).detach()
			})));
		});
		let library = uuid::Uuid::from_u128(42);
		let memory = Arc::new(MemoryClient::online(vec![LibraryInfo {
			id: library,
			name: "Demo".into(),
		}]));
		let home = local("/Local files");
		let nas = local("/Volumes/NAS archive");
		memory.set_folder(
			home.clone(),
			vec![file(&home, "local.txt", EntryKind::File)],
		);
		memory.set_folder(
			nas.clone(),
			vec![file(&nas, "Reports", EntryKind::Directory)],
		);
		let child = local("/Volumes/NAS archive/Reports");
		memory.set_folder(
			child.clone(),
			vec![file(&child, "report.txt", EntryKind::File)],
		);
		let session = cx.new(|_| ExplorerSession::new(ExplorerMode::Browse(home.clone())));
		session.update(cx, |session, cx| {
			session.connect(
				SessionLink {
					library,
					explorer: memory.clone(),
					search: Some(memory),
					events: None,
					group: None,
					paging: Paging::Paged,
				},
				cx,
			)
		});
		let pane = cx.update(|cx| ExplorerPane::build(session.clone(), cx));
		cx.run_until_parked();
		pane.read_with(cx, |pane, cx| {
			let source = pane.shown.as_ref().unwrap().source.read(cx);
			assert_eq!(source.row(0).unwrap().name.as_ref(), "local.txt");
		});
		// This is what selecting a different sidebar source does.
		session.update(cx, |session, cx| {
			session.navigate(ExplorerMode::Browse(nas.clone()), cx)
		});
		cx.run_until_parked();
		let folder_id = pane.read_with(cx, |pane, cx| {
			let source = pane.shown.as_ref().unwrap().source.read(cx);
			assert_eq!(source.row(0).unwrap().name.as_ref(), "Reports");
			source.row(0).unwrap().id
		});
		pane.update(cx, |pane, cx| pane.open(folder_id, cx));
		cx.run_until_parked();
		session.read_with(cx, |session, _| assert_eq!(session.path(), Some(&child)));
		pane.read_with(cx, |pane, cx| {
			assert_eq!(
				pane.shown
					.as_ref()
					.unwrap()
					.source
					.read(cx)
					.row(0)
					.unwrap()
					.name
					.as_ref(),
				"report.txt"
			)
		});
		session.update(cx, |session, cx| session.go_back(cx));
		cx.run_until_parked();
		session.read_with(cx, |session, _| assert_eq!(session.path(), Some(&nas)));
		session.update(cx, |session, cx| session.disconnect(cx));
		cx.run_until_parked();
		pane.read_with(cx, |pane, _| assert!(pane.shown.is_none()));
	}
}
