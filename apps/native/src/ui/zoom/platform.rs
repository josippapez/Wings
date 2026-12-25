//! The platform as GPUI sees it, with every window zoomed: a window reports its zoom (`zoom::fits`) times its display's
//! scale and as many times fewer points, and its input's positions in those points. Everything else is the platform's
//! own.
//!
//! GPUI has no zoom of its own: its `rem_size` scales only what is sized in rems, and every size in Wings is in `px`.
//! Its scale factor is what turns points into device pixels for layout, text, images and hit tests alike, so zooming it
//! zooms all of them at once. The renderer draws into the AppKit view's own drawable, which is as large as it is: a
//! zoomed scene fills it exactly.

use std::{
    cell::Cell,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use futures::channel::oneshot;
use gpui::{
    Action, AnyWindowHandle, BackgroundExecutor, Bounds, Capslock, ClipboardItem, CursorStyle, DispatchEventResult,
    FileDropEvent, ForegroundExecutor, GpuSpecs, Keymap, Menu, MenuItem, Modifiers, OwnedMenu, PathPromptOptions,
    Pixels, Platform, PlatformAtlas, PlatformDisplay, PlatformInput, PlatformInputHandler, PlatformKeyboardLayout,
    PlatformKeyboardMapper, PlatformTextSystem, PlatformWindow, Point, PromptButton, PromptLevel, RequestFrameOptions,
    Scene, ScreenCaptureSource, ScrollDelta, Size, SystemWindowTab, Task, WindowAppearance,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowId, WindowParams, WindowVisibility, point,
};
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};

use super::{fits, level, shown_in};

/// The platform, with its windows zoomed.
pub struct ZoomPlatform(Rc<dyn Platform>);

impl ZoomPlatform {
    pub fn wrap(platform: Rc<dyn Platform>) -> Rc<dyn Platform> {
        Rc::new(Self(platform))
    }
}

/// Half the height of the window's close, minimize and zoom buttons, in points, which AppKit draws at their size at any
/// zoom: they stay centred on the title bar's middle as it grows or shrinks.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const LIGHTS_HALF_HEIGHT: f32 = 7.0;

/// A window that draws at the zoom.
// The traffic lights' places are read on macOS alone.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct ZoomWindow {
    window: Box<dyn PlatformWindow>,
    id: WindowId,
    /// The least it lays out in: its minimum size, or the workspace's.
    least: Size<Pixels>,
    /// Where the window asked for its close, minimize and zoom buttons, at 100%.
    lights: Cell<Option<Point<Pixels>>>,
    /// The zoom the buttons were last put at.
    lights_at: Cell<f32>,
}

fn shrink(at: Point<Pixels>, zoom: f32) -> Point<Pixels> {
    point(at.x / zoom, at.y / zoom)
}

impl ZoomWindow {
    /// The zoom it draws at, at its size now.
    fn zoom(&self) -> f32 {
        fits(level(), self.window.content_size(), self.least)
    }

    /// Moves the buttons down as the title bar grows, so they stay on its middle, at the left edge they always have.
    #[cfg(target_os = "macos")]
    fn place_lights(&self, zoom: f32) {
        if self.lights_at.replace(zoom) == zoom {
            return;
        }
        if let Some(at) = self.lights.get() {
            let middle = f32::from(at.y) + LIGHTS_HALF_HEIGHT;
            self.window.set_traffic_light_position(point(at.x, Pixels::from(middle * zoom - LIGHTS_HALF_HEIGHT)));
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn place_lights(&self, _: f32) {}
}

/// `input` as it lands in the zoomed window: its positions and a trackpad's scroll in the window's zoomed points.
pub(crate) fn zoomed_input(input: PlatformInput, zoom: f32) -> PlatformInput {
    if zoom == 1.0 {
        return input;
    }
    let at = |p: Point<Pixels>| shrink(p, zoom);
    match input {
        PlatformInput::MouseDown(mut event) => {
            event.position = at(event.position);
            PlatformInput::MouseDown(event)
        }
        PlatformInput::MouseUp(mut event) => {
            event.position = at(event.position);
            PlatformInput::MouseUp(event)
        }
        PlatformInput::MousePressure(mut event) => {
            event.position = at(event.position);
            PlatformInput::MousePressure(event)
        }
        PlatformInput::MouseMove(mut event) => {
            event.position = at(event.position);
            PlatformInput::MouseMove(event)
        }
        PlatformInput::MouseExited(mut event) => {
            event.position = at(event.position);
            PlatformInput::MouseExited(event)
        }
        PlatformInput::Scroll(mut event) => {
            event.position = at(event.position);
            if let ScrollDelta::Pixels(delta) = event.delta {
                event.delta = ScrollDelta::Pixels(at(delta));
            }
            PlatformInput::Scroll(event)
        }
        PlatformInput::Pinch(mut event) => {
            event.position = at(event.position);
            PlatformInput::Pinch(event)
        }
        PlatformInput::LongPress(mut event) => {
            event.start_position = at(event.start_position);
            event.position = at(event.position);
            PlatformInput::LongPress(event)
        }
        PlatformInput::TouchDrag(mut event) => {
            event.start_position = at(event.start_position);
            event.position = at(event.position);
            PlatformInput::TouchDrag(event)
        }
        PlatformInput::BackGesture(mut event) => {
            event.start_position = at(event.start_position);
            PlatformInput::BackGesture(event)
        }
        PlatformInput::Touch(mut event) => {
            event.position = at(event.position);
            event.predicted_position = event.predicted_position.map(at);
            PlatformInput::Touch(event)
        }
        PlatformInput::FileDrop(event) => PlatformInput::FileDrop(match event {
            FileDropEvent::Entered { position, paths } => FileDropEvent::Entered { position: at(position), paths },
            FileDropEvent::Pending { position } => FileDropEvent::Pending { position: at(position) },
            FileDropEvent::Submit { position } => FileDropEvent::Submit { position: at(position) },
            other => other,
        }),
        other @ (PlatformInput::KeyDown(_) | PlatformInput::KeyUp(_) | PlatformInput::ModifiersChanged(_)) => other,
    }
}

impl Drop for ZoomWindow {
    fn drop(&mut self) {
        shown_in(self.id, None);
    }
}

impl HasWindowHandle for ZoomWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.window.window_handle()
    }
}

impl HasDisplayHandle for ZoomWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.window.display_handle()
    }
}

impl PlatformWindow for ZoomWindow {
    // What changes with the zoom.
    fn content_size(&self) -> Size<Pixels> {
        let zoom = self.zoom();
        self.window.content_size().map(|side| side / zoom)
    }
    fn scale_factor(&self) -> f32 {
        // Read as the window opens and after every resize or zoom (`Window::bounds_changed`), right after
        // `content_size`: what the window lays out at from then on.
        let zoom = self.zoom();
        shown_in(self.id, Some(zoom));
        self.place_lights(zoom);
        self.window.scale_factor() * zoom
    }
    fn mouse_position(&self) -> Point<Pixels> {
        shrink(self.window.mouse_position(), super::of_id(self.id))
    }
    fn resize(&mut self, size: Size<Pixels>) {
        let zoom = super::of_id(self.id);
        self.window.resize(size.map(|side| side * zoom));
    }
    // Input lands at the zoom the window was last laid out at: GPUI's hit tests are in those points.
    fn on_input(&self, mut callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        let id = self.id;
        self.window.on_input(Box::new(move |input| callback(zoomed_input(input, super::of_id(id)))));
    }
    fn on_resize(&self, mut callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        // GPUI reads the size and scale again itself (`Window::bounds_changed`); these are for its record.
        let least = self.least;
        self.window.on_resize(Box::new(move |size, scale| {
            let zoom = fits(level(), size, least);
            callback(size.map(|side| side / zoom), scale * zoom)
        }));
    }
    fn on_hit_test_native_view(&self, mut callback: Box<dyn FnMut(Point<Pixels>) -> Option<gpui::NativeViewId>>) {
        let id = self.id;
        self.window.on_hit_test_native_view(Box::new(move |at| callback(shrink(at, super::of_id(id)))));
    }
    fn update_ime_position(&self, bounds: Bounds<Pixels>) {
        self.window.update_ime_position(super::to_points(bounds, super::of_id(self.id)));
    }
    #[cfg(target_os = "macos")]
    fn set_traffic_light_position(&self, position: Point<Pixels>) {
        self.lights.set(Some(position));
        self.lights_at.set(f32::NAN);
        self.place_lights(super::of_id(self.id));
    }

    // The rest is the window's own: the screen's frame of it is in the screen's points.
    fn bounds(&self) -> Bounds<Pixels> {
        self.window.bounds()
    }
    fn is_maximized(&self) -> bool {
        self.window.is_maximized()
    }
    fn window_bounds(&self) -> WindowBounds {
        self.window.window_bounds()
    }
    fn appearance(&self) -> WindowAppearance {
        self.window.appearance()
    }
    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.window.display()
    }
    fn modifiers(&self) -> Modifiers {
        self.window.modifiers()
    }
    fn capslock(&self) -> Capslock {
        self.window.capslock()
    }
    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.window.set_input_handler(input_handler)
    }
    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.window.take_input_handler()
    }
    fn prompt(
        &self,
        level: PromptLevel,
        msg: &str,
        detail: Option<&str>,
        answers: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        self.window.prompt(level, msg, detail, answers)
    }
    fn activate(&self) {
        self.window.activate()
    }
    fn request_attention(&self) {
        self.window.request_attention()
    }
    fn is_active(&self) -> bool {
        self.window.is_active()
    }
    fn visibility(&self) -> WindowVisibility {
        self.window.visibility()
    }
    fn is_hovered(&self) -> bool {
        self.window.is_hovered()
    }
    fn background_appearance(&self) -> WindowBackgroundAppearance {
        self.window.background_appearance()
    }
    fn set_title(&mut self, title: &str) {
        self.window.set_title(title)
    }
    fn set_background_appearance(&self, background_appearance: WindowBackgroundAppearance) {
        self.window.set_background_appearance(background_appearance)
    }
    fn minimize(&self) {
        self.window.minimize()
    }
    fn zoom(&self) {
        self.window.zoom()
    }
    fn toggle_fullscreen(&self) {
        self.window.toggle_fullscreen()
    }
    fn is_fullscreen(&self) -> bool {
        self.window.is_fullscreen()
    }
    fn debug_state(&self) -> serde_json::Value {
        self.window.debug_state()
    }
    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        self.window.frame_waker()
    }
    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        self.window.on_request_frame(callback)
    }
    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.window.on_active_status_change(callback)
    }
    fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>) {
        self.window.on_visibility_change(callback)
    }
    fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.window.on_hover_status_change(callback)
    }
    fn on_moved(&self, callback: Box<dyn FnMut()>) {
        self.window.on_moved(callback)
    }
    fn on_display_changed(&self, callback: Box<dyn FnMut()>) {
        self.window.on_display_changed(callback)
    }
    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.window.on_should_close(callback)
    }
    fn on_hit_test_window_control(&self, callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
        self.window.on_hit_test_window_control(callback)
    }
    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        self.window.on_close(callback)
    }
    unsafe fn attach_native_view(
        &self,
        id: gpui::NativeViewId,
        view: std::ptr::NonNull<std::ffi::c_void>,
    ) -> Option<Box<dyn std::any::Any>> {
        // SAFETY: the caller's promise about `view`, passed on as it came.
        unsafe { self.window.attach_native_view(id, view) }
    }
    fn set_focused_native_view(&self, id: Option<gpui::NativeViewId>) {
        self.window.set_focused_native_view(id)
    }
    fn on_native_view_focused(&self, callback: Box<dyn FnMut(gpui::NativeViewId)>) {
        self.window.on_native_view_focused(callback)
    }
    fn on_key_down_before_native_view(&self, callback: Box<dyn FnMut(gpui::KeyDownEvent) -> bool>) {
        self.window.on_key_down_before_native_view(callback)
    }
    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        self.window.on_appearance_changed(callback)
    }
    fn draw(&self, scene: &Scene) {
        self.window.draw(scene)
    }
    fn schedule_frame(&self) {
        self.window.schedule_frame()
    }
    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.window.sprite_atlas()
    }
    fn is_subpixel_rendering_supported(&self) -> bool {
        self.window.is_subpixel_rendering_supported()
    }
    fn get_title(&self) -> String {
        self.window.get_title()
    }
    fn tabbed_windows(&self) -> Option<Vec<SystemWindowTab>> {
        self.window.tabbed_windows()
    }
    fn tab_bar_visible(&self) -> bool {
        self.window.tab_bar_visible()
    }
    fn set_edited(&mut self, edited: bool) {
        self.window.set_edited(edited)
    }
    fn set_document_path(&self, path: Option<&Path>) {
        self.window.set_document_path(path)
    }
    fn toggle_simple_fullscreen(&self) {
        self.window.toggle_simple_fullscreen()
    }
    fn is_simple_fullscreen(&self) -> bool {
        self.window.is_simple_fullscreen()
    }
    #[cfg(windows)]
    fn get_raw_handle(&self) -> windows::Win32::Foundation::HWND {
        self.window.get_raw_handle()
    }
    #[cfg(target_os = "macos")]
    fn set_native_titlebar_visibility(&self, visible: bool) {
        self.window.set_native_titlebar_visibility(visible)
    }
    fn show_character_palette(&self) {
        self.window.show_character_palette()
    }
    fn titlebar_double_click(&self, is_resizable: bool, is_minimizable: bool) {
        self.window.titlebar_double_click(is_resizable, is_minimizable)
    }
    fn on_move_tab_to_new_window(&self, callback: Box<dyn FnMut()>) {
        self.window.on_move_tab_to_new_window(callback)
    }
    fn on_merge_all_windows(&self, callback: Box<dyn FnMut()>) {
        self.window.on_merge_all_windows(callback)
    }
    fn on_select_previous_tab(&self, callback: Box<dyn FnMut()>) {
        self.window.on_select_previous_tab(callback)
    }
    fn on_select_next_tab(&self, callback: Box<dyn FnMut()>) {
        self.window.on_select_next_tab(callback)
    }
    fn on_toggle_tab_bar(&self, callback: Box<dyn FnMut()>) {
        self.window.on_toggle_tab_bar(callback)
    }
    fn merge_all_windows(&self) {
        self.window.merge_all_windows()
    }
    fn move_tab_to_new_window(&self) {
        self.window.move_tab_to_new_window()
    }
    fn toggle_window_tab_overview(&self) {
        self.window.toggle_window_tab_overview()
    }
    fn set_tabbing_identifier(&self, identifier: Option<String>) {
        self.window.set_tabbing_identifier(identifier)
    }
    fn native_window_state(&self) -> Option<Vec<u8>> {
        self.window.native_window_state()
    }
    fn restore_native_window_state(&self, state: &[u8]) {
        self.window.restore_native_window_state(state)
    }
    fn set_app_id(&mut self, app_id: &str) {
        self.window.set_app_id(app_id)
    }
    fn start_window_move(&self) {
        self.window.start_window_move()
    }
    fn can_start_external_drag(&self) -> bool {
        self.window.can_start_external_drag()
    }
    fn start_external_drag(&self, payload: &gpui::ExternalDragPayload) -> bool {
        self.window.start_external_drag(payload)
    }
    fn gpu_specs(&self) -> Option<GpuSpecs> {
        self.window.gpu_specs()
    }
    fn play_system_bell(&self) {
        self.window.play_system_bell()
    }
    // debt: the accessibility tree's frames are in the zoomed points, so VoiceOver's outlines sit `level` times off the
    // window's top left away from 100%; GPUI keeps its tree's root private, so its transform can't be set from here.
    fn a11y_init(&self, callbacks: gpui::A11yCallbacks) {
        self.window.a11y_init(callbacks)
    }
    fn a11y_tree_update(&self, tree_update: accesskit::TreeUpdate) {
        self.window.a11y_tree_update(tree_update)
    }
    fn a11y_update_window_bounds(&self) {
        self.window.a11y_update_window_bounds()
    }
    #[cfg(feature = "test-support")]
    fn render_to_image(&self, scene: &Scene) -> gpui::Result<image::RgbaImage> {
        self.window.render_to_image(scene)
    }
}

impl Platform for ZoomPlatform {
    fn open_window(&self, handle: AnyWindowHandle, options: WindowParams) -> gpui::Result<Box<dyn PlatformWindow>> {
        let lights = options.titlebar.as_ref().and_then(|titlebar| titlebar.traffic_light_position);
        let least = options.window_min_size.unwrap_or_else(super::laid_out_min);
        let id = handle.window_id();
        let window = self.0.open_window(handle, options)?;
        Ok(Box::new(ZoomWindow { window, id, least, lights: Cell::new(lights), lights_at: Cell::new(1.0) }))
    }

    fn platform_info(&self) -> gpui::PlatformInfo {
        self.0.platform_info()
    }
    fn background_executor(&self) -> BackgroundExecutor {
        self.0.background_executor()
    }
    fn foreground_executor(&self) -> ForegroundExecutor {
        self.0.foreground_executor()
    }
    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.0.text_system()
    }
    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        self.0.run(on_finish_launching)
    }
    fn quit(&self) {
        self.0.quit()
    }
    fn set_initial_windowing(&self, request: gpui::WindowingRequest) {
        self.0.set_initial_windowing(request)
    }
    fn request_windowing(&self, request: gpui::WindowingRequest) -> Task<gpui::Result<()>> {
        self.0.request_windowing(request)
    }
    fn restart(&self, binary_path: Option<PathBuf>, arguments: Vec<OsString>) {
        self.0.restart(binary_path, arguments)
    }
    fn activate(&self, ignoring_other_apps: bool) {
        self.0.activate(ignoring_other_apps)
    }
    fn set_activation_policy(&self, policy: gpui::ActivationPolicy) {
        self.0.set_activation_policy(policy)
    }
    fn hide(&self) {
        self.0.hide()
    }
    fn hide_other_apps(&self) {
        self.0.hide_other_apps()
    }
    fn unhide_other_apps(&self) {
        self.0.unhide_other_apps()
    }
    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        self.0.displays()
    }
    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        self.0.primary_display()
    }
    fn on_displays_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.on_displays_changed(callback)
    }
    fn active_window(&self) -> Option<AnyWindowHandle> {
        self.0.active_window()
    }
    fn window_stack(&self) -> Option<Vec<AnyWindowHandle>> {
        self.0.window_stack()
    }
    fn is_screen_capture_supported(&self) -> bool {
        self.0.is_screen_capture_supported()
    }
    fn screen_capture_sources(&self) -> oneshot::Receiver<gpui::Result<Vec<Rc<dyn ScreenCaptureSource>>>> {
        self.0.screen_capture_sources()
    }
    fn window_appearance(&self) -> WindowAppearance {
        self.0.window_appearance()
    }
    fn set_window_appearance(&self, appearance: Option<WindowAppearance>) {
        self.0.set_window_appearance(appearance)
    }
    fn open_url(&self, url: &str) {
        self.0.open_url(url)
    }
    fn on_open_urls(&self, callback: Box<dyn FnMut(Vec<String>)>) {
        self.0.on_open_urls(callback)
    }
    fn register_url_scheme(&self, url: &str) -> Task<gpui::Result<()>> {
        self.0.register_url_scheme(url)
    }
    fn prompt_for_paths(&self, options: PathPromptOptions) -> oneshot::Receiver<gpui::Result<Option<Vec<PathBuf>>>> {
        self.0.prompt_for_paths(options)
    }
    fn prompt_for_new_path(
        &self,
        directory: &Path,
        suggested_name: Option<&str>,
    ) -> oneshot::Receiver<gpui::Result<Option<PathBuf>>> {
        self.0.prompt_for_new_path(directory, suggested_name)
    }
    fn can_select_mixed_files_and_dirs(&self) -> bool {
        self.0.can_select_mixed_files_and_dirs()
    }
    fn reveal_path(&self, path: &Path) {
        self.0.reveal_path(path)
    }
    fn open_with_system(&self, path: &Path) {
        self.0.open_with_system(path)
    }
    fn on_quit(&self, callback: Box<dyn FnMut() -> bool>) {
        self.0.on_quit(callback)
    }
    fn on_reopen(&self, callback: Box<dyn FnMut()>) {
        self.0.on_reopen(callback)
    }
    fn on_system_sleep(&self, callback: Box<dyn FnMut()>) {
        self.0.on_system_sleep(callback)
    }
    fn on_system_wake(&self, callback: Box<dyn FnMut()>) {
        self.0.on_system_wake(callback)
    }
    fn set_menus(&self, menus: Vec<Menu>, keymap: &Keymap) {
        self.0.set_menus(menus, keymap)
    }
    fn get_menus(&self) -> Option<Vec<OwnedMenu>> {
        self.0.get_menus()
    }
    fn set_dock_menu(&self, menu: Vec<MenuItem>, keymap: &Keymap) {
        self.0.set_dock_menu(menu, keymap)
    }
    fn add_recent_document(&self, path: &Path) {
        self.0.add_recent_document(path)
    }
    fn on_app_menu_action(&self, callback: Box<dyn FnMut(&dyn Action)>) {
        self.0.on_app_menu_action(callback)
    }
    fn on_will_open_app_menu(&self, callback: Box<dyn FnMut()>) {
        self.0.on_will_open_app_menu(callback)
    }
    fn on_validate_app_menu_command(&self, callback: Box<dyn FnMut(&dyn Action) -> bool>) {
        self.0.on_validate_app_menu_command(callback)
    }
    fn debug_state(&self) -> serde_json::Value {
        self.0.debug_state()
    }
    fn thermal_state(&self) -> gpui::ThermalState {
        self.0.thermal_state()
    }
    fn on_thermal_state_change(&self, callback: Box<dyn FnMut()>) {
        self.0.on_thermal_state_change(callback)
    }
    fn prevent_idle_sleep(&self, reason: &str) -> Task<gpui::Result<gpui::ActivityGuard>> {
        self.0.prevent_idle_sleep(reason)
    }
    fn power_mode(&self) -> gpui::PowerMode {
        self.0.power_mode()
    }
    fn on_power_mode_change(&self, callback: Box<dyn FnMut()>) {
        self.0.on_power_mode_change(callback)
    }
    fn set_app_identity(&self, identifier: &str, name: &str) {
        self.0.set_app_identity(identifier, name)
    }
    fn show_system_notification(&self, notification: gpui::SystemNotification) {
        self.0.show_system_notification(notification)
    }
    fn dismiss_system_notification(&self, tag: &str) -> Task<()> {
        self.0.dismiss_system_notification(tag)
    }
    fn on_system_notification_response(&self, callback: Box<dyn FnMut(gpui::SystemNotificationResponse)>) {
        self.0.on_system_notification_response(callback)
    }
    fn graphical_environment(&self) -> Option<gpui::GraphicalEnvironment> {
        self.0.graphical_environment()
    }
    fn app_path(&self) -> gpui::Result<PathBuf> {
        self.0.app_path()
    }
    fn path_for_auxiliary_executable(&self, name: &str) -> gpui::Result<PathBuf> {
        self.0.path_for_auxiliary_executable(name)
    }
    fn set_cursor_style(&self, style: CursorStyle) {
        self.0.set_cursor_style(style)
    }
    fn hide_cursor_until_mouse_moves(&self) {
        self.0.hide_cursor_until_mouse_moves()
    }
    fn is_cursor_visible(&self) -> bool {
        self.0.is_cursor_visible()
    }
    fn should_auto_hide_scrollbars(&self) -> bool {
        self.0.should_auto_hide_scrollbars()
    }
    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        self.0.read_from_clipboard()
    }
    fn write_to_clipboard(&self, item: ClipboardItem) {
        self.0.write_to_clipboard(item)
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        self.0.read_from_primary()
    }
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    fn write_to_primary(&self, item: ClipboardItem) {
        self.0.write_to_primary(item)
    }
    #[cfg(target_os = "macos")]
    fn read_from_find_pasteboard(&self) -> Option<ClipboardItem> {
        self.0.read_from_find_pasteboard()
    }
    #[cfg(target_os = "macos")]
    fn write_to_find_pasteboard(&self, item: ClipboardItem) {
        self.0.write_to_find_pasteboard(item)
    }
    fn write_credentials(&self, url: &str, username: &str, password: &[u8]) -> Task<gpui::Result<()>> {
        self.0.write_credentials(url, username, password)
    }
    #[cfg(target_os = "macos")]
    fn write_credentials_if_not_exists(&self, url: &str, username: &str, password: &[u8]) -> Task<gpui::Result<bool>> {
        self.0.write_credentials_if_not_exists(url, username, password)
    }
    fn read_credentials(&self, url: &str) -> Task<gpui::Result<Option<(String, Vec<u8>)>>> {
        self.0.read_credentials(url)
    }
    fn delete_credentials(&self, url: &str) -> Task<gpui::Result<()>> {
        self.0.delete_credentials(url)
    }
    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        self.0.keyboard_layout()
    }
    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        self.0.keyboard_mapper()
    }
    fn on_keyboard_layout_change(&self, callback: Box<dyn FnMut()>) {
        self.0.on_keyboard_layout_change(callback)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{MouseButton, MouseDownEvent, ScrollEvent, px};

    #[test]
    fn a_click_and_a_scroll_land_in_the_zoomed_points() {
        let down = PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position: point(px(300.0), px(150.0)),
            ..Default::default()
        });
        let PlatformInput::MouseDown(down) = zoomed_input(down, 1.5) else { panic!("a press") };
        assert_eq!(down.position, point(px(200.0), px(100.0)));
        let scroll = PlatformInput::Scroll(ScrollEvent {
            position: point(px(100.0), px(100.0)),
            delta: ScrollDelta::Pixels(point(px(0.0), px(-40.0))),
            ..Default::default()
        });
        let PlatformInput::Scroll(scroll) = zoomed_input(scroll, 2.0) else { panic!("a scroll") };
        assert_eq!(scroll.position, point(px(50.0), px(50.0)));
        assert!(matches!(scroll.delta, ScrollDelta::Pixels(delta) if delta == point(px(0.0), px(-20.0))));
    }
}
