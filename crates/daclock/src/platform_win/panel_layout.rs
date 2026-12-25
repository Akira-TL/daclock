use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::HFONT;
use windows::Win32::UI::Controls::{TBS_AUTOTICKS, TRACKBAR_CLASSW};
use windows::Win32::UI::WindowsAndMessaging::{
    BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_GROUPBOX, BS_PUSHBUTTON, CBS_DROPDOWNLIST,
    WINDOW_STYLE, WS_GROUP, WS_TABSTOP, WS_VSCROLL,
};

use crate::host_config::HostConfig;
use crate::i18n::Strings;
use crate::platform_win::win32_ui::{Rect, create_control};

pub(crate) const ID_STATUS_MODE: usize = 2001;
pub(crate) const ID_STATUS_HW: usize = 2031;
pub(crate) const ID_STATUS_SRC: usize = 2032;
pub(crate) const ID_STATUS_NOTE: usize = 2033;
pub(crate) const ID_COMBO_PHYSICAL: usize = 2002;
pub(crate) const ID_COMBO_VIRTUAL: usize = 2003;
pub(crate) const ID_COMBO_FORMAT: usize = 2008;
pub(crate) const ID_CHECK_AUTO_ROUTE: usize = 2004;
pub(crate) const ID_BTN_REFRESH: usize = 2005;
pub(crate) const ID_BTN_APPLY: usize = 2006;
pub(crate) const ID_BTN_DOWNLOAD_VBCABLE: usize = 2007;
pub(crate) const ID_RADIO_AUTO: usize = 2010;
pub(crate) const ID_RADIO_FOCUS: usize = 2011;
pub(crate) const ID_RADIO_GAMING: usize = 2012;
pub(crate) const ID_SLIDER_PRIMARY: usize = 2020;
pub(crate) const ID_LABEL_PRIMARY: usize = 2021;
pub(crate) const ID_SLIDER_SYSTEM: usize = 2022;
pub(crate) const ID_LABEL_SYSTEM: usize = 2023;
pub(crate) const ID_CHECK_DUCKING: usize = 2024;
pub(crate) const ID_COMBO_LOUDNESS: usize = 2025;
pub(crate) const ID_SLIDER_LOUD_TARGET: usize = 2026;
pub(crate) const ID_SLIDER_LOUD_BOOST: usize = 2027;
pub(crate) const ID_SLIDER_LOUD_COMP: usize = 2028;
pub(crate) const ID_SLIDER_LOUD_RELEASE: usize = 2029;
pub(crate) const ID_CHECK_HIDE_TRAY: usize = 2040;
pub(crate) const ID_CHECK_START_MINIMIZED: usize = 2041;
pub(crate) const ID_COMBO_LANGUAGE: usize = 2042;
pub(crate) const ID_BTN_HIDE_TO_BG: usize = 2043;
pub(crate) const ID_BTN_CHECK_UPDATE: usize = 2044;
pub(crate) const ID_BTN_QUIT_APP: usize = 2045;

pub(crate) struct PanelControls {
    pub(crate) group_status: HWND,
    pub(crate) status_mode_hwnd: HWND,
    pub(crate) status_hw_hwnd: HWND,
    pub(crate) status_src_hwnd: HWND,
    pub(crate) status_note_hwnd: HWND,
    pub(crate) group_devices: HWND,
    pub(crate) lbl_physical: HWND,
    pub(crate) physical_combo: HWND,
    pub(crate) lbl_virtual: HWND,
    pub(crate) virtual_combo: HWND,
    pub(crate) lbl_format: HWND,
    pub(crate) format_combo: HWND,
    pub(crate) auto_route_check: HWND,
    pub(crate) btn_refresh: HWND,
    pub(crate) btn_apply: HWND,
    pub(crate) btn_vbcable: HWND,
    pub(crate) group_mode: HWND,
    pub(crate) radio_auto: HWND,
    pub(crate) radio_focus: HWND,
    pub(crate) radio_gaming: HWND,
    pub(crate) group_mixer: HWND,
    pub(crate) lbl_primary_gain: HWND,
    pub(crate) primary_slider: HWND,
    pub(crate) primary_label: HWND,
    pub(crate) lbl_system_gain: HWND,
    pub(crate) system_slider: HWND,
    pub(crate) system_label: HWND,
    pub(crate) ducking_check: HWND,
    pub(crate) lbl_loudness: HWND,
    pub(crate) loudness_combo: HWND,
    pub(crate) lbl_loud_target: HWND,
    pub(crate) loud_target_slider: HWND,
    pub(crate) loud_target_val: HWND,
    pub(crate) lbl_loud_boost: HWND,
    pub(crate) loud_boost_slider: HWND,
    pub(crate) loud_boost_val: HWND,
    pub(crate) lbl_loud_comp: HWND,
    pub(crate) loud_comp_slider: HWND,
    pub(crate) loud_comp_val: HWND,
    pub(crate) lbl_loud_release: HWND,
    pub(crate) loud_release_slider: HWND,
    pub(crate) loud_release_val: HWND,
    pub(crate) group_bg: HWND,
    pub(crate) hide_tray_check: HWND,
    pub(crate) start_min_check: HWND,
    pub(crate) lbl_language: HWND,
    pub(crate) language_combo: HWND,
    pub(crate) btn_check_update: HWND,
    pub(crate) btn_hide_to_bg: HWND,
    pub(crate) btn_quit_app: HWND,
}

pub(crate) fn create_panel_controls(
    hwnd: HWND,
    font: HFONT,
    s: &Strings,
    config: &HostConfig,
) -> PanelControls {
    let trackbar_class = "msctls_trackbar32";
    let _ = TRACKBAR_CLASSW;
    let group_style = WINDOW_STYLE(BS_GROUPBOX as u32);
    let combo_style = WINDOW_STYLE(CBS_DROPDOWNLIST as u32) | WS_VSCROLL | WS_TABSTOP;
    let btn_style = WINDOW_STYLE(BS_PUSHBUTTON as u32) | WS_TABSTOP;
    let check_style = WINDOW_STYLE(BS_AUTOCHECKBOX as u32) | WS_TABSTOP;
    let static_style = WINDOW_STYLE(0);

    let group_status = create_control(
        hwnd,
        "BUTTON",
        s.group_status,
        group_style,
        Rect(18, 12, 588, 118),
        0,
        font,
    );
    let status_mode_hwnd = create_control(
        hwnd,
        "STATIC",
        s.status_init,
        static_style,
        Rect(32, 34, 560, 22),
        ID_STATUS_MODE,
        font,
    );
    let status_hw_hwnd = create_control(
        hwnd,
        "STATIC",
        "--",
        static_style,
        Rect(32, 58, 560, 22),
        ID_STATUS_HW,
        font,
    );
    let status_src_hwnd = create_control(
        hwnd,
        "STATIC",
        "--",
        static_style,
        Rect(32, 82, 560, 22),
        ID_STATUS_SRC,
        font,
    );
    let status_note_hwnd = create_control(
        hwnd,
        "STATIC",
        "--",
        static_style,
        Rect(32, 104, 560, 22),
        ID_STATUS_NOTE,
        font,
    );

    let group_devices = create_control(
        hwnd,
        "BUTTON",
        s.group_devices,
        group_style,
        Rect(18, 140, 588, 178),
        0,
        font,
    );
    let lbl_physical = create_control(
        hwnd,
        "STATIC",
        s.label_physical_dac,
        static_style,
        Rect(32, 168, 108, 24),
        0,
        font,
    );
    let physical_combo = create_control(
        hwnd,
        "COMBOBOX",
        "",
        combo_style,
        Rect(144, 164, 448, 220),
        ID_COMBO_PHYSICAL,
        font,
    );
    let lbl_virtual = create_control(
        hwnd,
        "STATIC",
        s.label_virtual_cable,
        static_style,
        Rect(32, 200, 108, 24),
        0,
        font,
    );
    let virtual_combo = create_control(
        hwnd,
        "COMBOBOX",
        "",
        combo_style,
        Rect(144, 196, 448, 220),
        ID_COMBO_VIRTUAL,
        font,
    );
    let lbl_format = create_control(
        hwnd,
        "STATIC",
        s.label_default_format,
        static_style,
        Rect(32, 232, 108, 24),
        0,
        font,
    );
    let format_combo = create_control(
        hwnd,
        "COMBOBOX",
        "",
        combo_style,
        Rect(144, 228, 236, 240),
        ID_COMBO_FORMAT,
        font,
    );
    let auto_route_check = create_control(
        hwnd,
        "BUTTON",
        s.check_auto_route,
        check_style,
        Rect(32, 260, 556, 22),
        ID_CHECK_AUTO_ROUTE,
        font,
    );
    let btn_refresh = create_control(
        hwnd,
        "BUTTON",
        s.btn_refresh,
        btn_style,
        Rect(32, 286, 116, 26),
        ID_BTN_REFRESH,
        font,
    );
    let btn_apply = create_control(
        hwnd,
        "BUTTON",
        s.btn_apply,
        btn_style,
        Rect(160, 286, 140, 26),
        ID_BTN_APPLY,
        font,
    );
    let btn_vbcable = create_control(
        hwnd,
        "BUTTON",
        s.btn_download_vbcable,
        btn_style,
        Rect(312, 286, 280, 26),
        ID_BTN_DOWNLOAD_VBCABLE,
        font,
    );

    let group_mode = create_control(
        hwnd,
        "BUTTON",
        s.group_mode,
        group_style,
        Rect(18, 326, 588, 102),
        0,
        font,
    );
    let radio_auto = create_control(
        hwnd,
        "BUTTON",
        s.radio_auto,
        WINDOW_STYLE(BS_AUTORADIOBUTTON as u32) | WS_GROUP | WS_TABSTOP,
        Rect(32, 350, 560, 22),
        ID_RADIO_AUTO,
        font,
    );
    let radio_focus = create_control(
        hwnd,
        "BUTTON",
        s.radio_focus,
        WINDOW_STYLE(BS_AUTORADIOBUTTON as u32),
        Rect(32, 376, 560, 22),
        ID_RADIO_FOCUS,
        font,
    );
    let radio_gaming = create_control(
        hwnd,
        "BUTTON",
        s.radio_gaming,
        WINDOW_STYLE(BS_AUTORADIOBUTTON as u32),
        Rect(32, 402, 560, 22),
        ID_RADIO_GAMING,
        font,
    );

    let group_mixer = create_control(
        hwnd,
        "BUTTON",
        s.group_mixer,
        group_style,
        Rect(18, 436, 588, 184),
        0,
        font,
    );
    let lbl_primary_gain = create_control(
        hwnd,
        "STATIC",
        s.label_primary_gain,
        static_style,
        Rect(32, 460, 108, 22),
        0,
        font,
    );
    let primary_slider = create_control(
        hwnd,
        trackbar_class,
        "",
        WINDOW_STYLE(TBS_AUTOTICKS) | WS_TABSTOP,
        Rect(144, 456, 356, 26),
        ID_SLIDER_PRIMARY,
        font,
    );
    let primary_label = create_control(
        hwnd,
        "STATIC",
        &format!("{:>3.0} dB", config.primary_gain_db),
        static_style,
        Rect(508, 460, 84, 22),
        ID_LABEL_PRIMARY,
        font,
    );
    let lbl_system_gain = create_control(
        hwnd,
        "STATIC",
        s.label_system_gain,
        static_style,
        Rect(32, 486, 108, 22),
        0,
        font,
    );
    let system_slider = create_control(
        hwnd,
        trackbar_class,
        "",
        WINDOW_STYLE(TBS_AUTOTICKS) | WS_TABSTOP,
        Rect(144, 482, 356, 26),
        ID_SLIDER_SYSTEM,
        font,
    );
    let system_label = create_control(
        hwnd,
        "STATIC",
        &format!("{:>3.0} dB", config.system_gain_db),
        static_style,
        Rect(508, 486, 84, 22),
        ID_LABEL_SYSTEM,
        font,
    );
    let ducking_check = create_control(
        hwnd,
        "BUTTON",
        s.check_ducking,
        check_style,
        Rect(32, 510, 520, 20),
        ID_CHECK_DUCKING,
        font,
    );
    let lbl_loudness = create_control(
        hwnd,
        "STATIC",
        s.label_loudness_eq,
        static_style,
        Rect(32, 536, 108, 22),
        0,
        font,
    );
    let loudness_combo = create_control(
        hwnd,
        "COMBOBOX",
        "",
        combo_style,
        Rect(144, 532, 444, 180),
        ID_COMBO_LOUDNESS,
        font,
    );
    let eq = config.system_loudness_eq;
    let lbl_loud_target = create_control(
        hwnd,
        "STATIC",
        s.label_loudness_target,
        static_style,
        Rect(32, 564, 68, 20),
        0,
        font,
    );
    let loud_target_slider = create_control(
        hwnd,
        trackbar_class,
        "",
        WINDOW_STYLE(TBS_AUTOTICKS) | WS_TABSTOP,
        Rect(102, 560, 134, 24),
        ID_SLIDER_LOUD_TARGET,
        font,
    );
    let loud_target_val = create_control(
        hwnd,
        "STATIC",
        &format!("{:.0} LUFS", eq.target_lufs),
        static_style,
        Rect(238, 564, 62, 20),
        0,
        font,
    );
    let lbl_loud_boost = create_control(
        hwnd,
        "STATIC",
        s.label_loudness_boost,
        static_style,
        Rect(312, 564, 68, 20),
        0,
        font,
    );
    let loud_boost_slider = create_control(
        hwnd,
        trackbar_class,
        "",
        WINDOW_STYLE(TBS_AUTOTICKS) | WS_TABSTOP,
        Rect(382, 560, 146, 24),
        ID_SLIDER_LOUD_BOOST,
        font,
    );
    let loud_boost_val = create_control(
        hwnd,
        "STATIC",
        &format!("+{:.0} dB", eq.max_boost_db),
        static_style,
        Rect(532, 564, 58, 20),
        0,
        font,
    );
    let lbl_loud_comp = create_control(
        hwnd,
        "STATIC",
        s.label_loudness_comp,
        static_style,
        Rect(32, 592, 68, 20),
        0,
        font,
    );
    let loud_comp_slider = create_control(
        hwnd,
        trackbar_class,
        "",
        WINDOW_STYLE(TBS_AUTOTICKS) | WS_TABSTOP,
        Rect(102, 588, 134, 24),
        ID_SLIDER_LOUD_COMP,
        font,
    );
    let loud_comp_val = create_control(
        hwnd,
        "STATIC",
        &format!("{:.1}:1", eq.compression_ratio),
        static_style,
        Rect(238, 592, 62, 20),
        0,
        font,
    );
    let lbl_loud_release = create_control(
        hwnd,
        "STATIC",
        s.label_loudness_release,
        static_style,
        Rect(312, 592, 68, 20),
        0,
        font,
    );
    let loud_release_slider = create_control(
        hwnd,
        trackbar_class,
        "",
        WINDOW_STYLE(TBS_AUTOTICKS) | WS_TABSTOP,
        Rect(382, 588, 146, 24),
        ID_SLIDER_LOUD_RELEASE,
        font,
    );
    let loud_release_val = create_control(
        hwnd,
        "STATIC",
        &format!("{:.0} ms", eq.release_ms),
        static_style,
        Rect(532, 592, 58, 20),
        0,
        font,
    );

    let group_bg = create_control(
        hwnd,
        "BUTTON",
        s.group_background,
        group_style,
        Rect(18, 628, 588, 96),
        0,
        font,
    );
    let hide_tray_check = create_control(
        hwnd,
        "BUTTON",
        s.check_hide_tray,
        check_style,
        Rect(32, 650, 556, 22),
        ID_CHECK_HIDE_TRAY,
        font,
    );
    let start_min_check = create_control(
        hwnd,
        "BUTTON",
        s.check_start_minimized,
        check_style,
        Rect(32, 674, 556, 22),
        ID_CHECK_START_MINIMIZED,
        font,
    );
    let lbl_language = create_control(
        hwnd,
        "STATIC",
        s.label_language,
        static_style,
        Rect(32, 698, 108, 22),
        0,
        font,
    );
    let language_combo = create_control(
        hwnd,
        "COMBOBOX",
        "",
        combo_style,
        Rect(144, 694, 166, 160),
        ID_COMBO_LANGUAGE,
        font,
    );
    let btn_check_update = create_control(
        hwnd,
        "BUTTON",
        s.btn_check_update,
        btn_style,
        Rect(320, 694, 84, 26),
        ID_BTN_CHECK_UPDATE,
        font,
    );
    let btn_hide_to_bg = create_control(
        hwnd,
        "BUTTON",
        s.btn_hide_to_bg,
        btn_style,
        Rect(412, 694, 84, 26),
        ID_BTN_HIDE_TO_BG,
        font,
    );
    let btn_quit_app = create_control(
        hwnd,
        "BUTTON",
        s.btn_quit_app,
        btn_style,
        Rect(504, 694, 88, 26),
        ID_BTN_QUIT_APP,
        font,
    );

    PanelControls {
        group_status,
        status_mode_hwnd,
        status_hw_hwnd,
        status_src_hwnd,
        status_note_hwnd,
        group_devices,
        lbl_physical,
        physical_combo,
        lbl_virtual,
        virtual_combo,
        lbl_format,
        format_combo,
        auto_route_check,
        btn_refresh,
        btn_apply,
        btn_vbcable,
        group_mode,
        radio_auto,
        radio_focus,
        radio_gaming,
        group_mixer,
        lbl_primary_gain,
        primary_slider,
        primary_label,
        lbl_system_gain,
        system_slider,
        system_label,
        ducking_check,
        lbl_loudness,
        loudness_combo,
        lbl_loud_target,
        loud_target_slider,
        loud_target_val,
        lbl_loud_boost,
        loud_boost_slider,
        loud_boost_val,
        lbl_loud_comp,
        loud_comp_slider,
        loud_comp_val,
        lbl_loud_release,
        loud_release_slider,
        loud_release_val,
        group_bg,
        hide_tray_check,
        start_min_check,
        lbl_language,
        language_combo,
        btn_check_update,
        btn_hide_to_bg,
        btn_quit_app,
    }
}
