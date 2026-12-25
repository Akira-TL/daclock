use daclock_ipc::OperatingMode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UiLanguage {
    #[default]
    Auto,
    ZhCn,
    EnUs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedLang {
    ZhCn,
    EnUs,
}

impl UiLanguage {
    pub fn resolve(self) -> ResolvedLang {
        match self {
            Self::ZhCn => ResolvedLang::ZhCn,
            Self::EnUs => ResolvedLang::EnUs,
            Self::Auto => detect_system_language(),
        }
    }
}

#[cfg(windows)]
fn detect_system_language() -> ResolvedLang {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    let primary = lang_id & 0x03FF;
    if primary == 0x04 {
        ResolvedLang::ZhCn
    } else {
        ResolvedLang::EnUs
    }
}

#[cfg(not(windows))]
fn detect_system_language() -> ResolvedLang {
    let env_lang = std::env::var("LANG")
        .or_else(|_| std::env::var("LC_ALL"))
        .unwrap_or_default()
        .to_lowercase();
    if env_lang.starts_with("zh") {
        ResolvedLang::ZhCn
    } else {
        ResolvedLang::EnUs
    }
}

pub struct Strings {
    pub window_title: &'static str,
    pub tray_tooltip: &'static str,
    pub group_status: &'static str,
    pub group_devices: &'static str,
    pub group_mode: &'static str,
    pub group_mixer: &'static str,
    pub group_background: &'static str,
    pub label_physical_dac: &'static str,
    pub label_virtual_cable: &'static str,
    pub label_default_format: &'static str,
    pub label_language: &'static str,
    pub label_primary_gain: &'static str,
    pub label_system_gain: &'static str,
    pub label_loudness_eq: &'static str,
    pub label_loudness_target: &'static str,
    pub label_loudness_boost: &'static str,
    pub label_loudness_comp: &'static str,
    pub label_loudness_release: &'static str,
    pub loudness_off: &'static str,
    pub loudness_media: &'static str,
    pub loudness_gaming: &'static str,
    pub loudness_night: &'static str,
    pub loudness_custom: &'static str,
    pub check_auto_route: &'static str,
    pub check_ducking: &'static str,
    pub check_hide_tray: &'static str,
    pub check_start_minimized: &'static str,
    pub btn_refresh: &'static str,
    pub btn_apply: &'static str,
    pub btn_download_vbcable: &'static str,
    pub btn_check_update: &'static str,
    pub btn_hide_to_bg: &'static str,
    pub btn_quit_app: &'static str,
    pub radio_auto: &'static str,
    pub radio_focus: &'static str,
    pub radio_gaming: &'static str,
    pub virtual_none_option: &'static str,
    pub lang_auto: &'static str,
    pub lang_zh: &'static str,
    pub lang_en: &'static str,
    pub status_mode_prefix: &'static str,
    pub status_hw_prefix: &'static str,
    pub status_src_prefix: &'static str,
    pub status_note_prefix: &'static str,
    pub status_init: &'static str,
    pub status_standby_src: &'static str,
    pub status_virtual_ready: &'static str,
    pub status_virtual_missing: &'static str,
    pub status_integer_downsample: &'static str,
    pub status_channels_unit: &'static str,
    pub tray_open_panel: &'static str,
    pub tray_mode_auto: &'static str,
    pub tray_mode_focus: &'static str,
    pub tray_mode_gaming: &'static str,
    pub tray_hide_icon: &'static str,
    pub tray_check_update: &'static str,
    pub tray_switch_lang: &'static str,
    pub tray_exit: &'static str,
    pub note_ready_auto: &'static str,
    pub note_missing_virtual: &'static str,
    pub note_applied_active: &'static str,
    pub note_applied_standby: &'static str,
    pub note_mode_updated: &'static str,
    pub note_rate_failed: &'static str,
    pub note_exclusive_failed: &'static str,
    pub note_device_switch_failed: &'static str,
    pub note_render_error: &'static str,
    pub note_hidden_tray_hint: &'static str,
    pub hide_tray_dialog_title: &'static str,
    pub hide_tray_dialog_body: &'static str,
    pub update_dialog_title: &'static str,
    pub update_up_to_date: &'static str,
    pub update_available_fmt: &'static str,
    pub update_failed_prefix: &'static str,
    pub vbcable_dialog_title: &'static str,
    pub vbcable_dialog_body: &'static str,
    pub err_no_physical_dac: &'static str,
    pub err_startup_failed: &'static str,
}

pub const ZH_CN: Strings = Strings {
    window_title: "DacLock — Windows 动态采样率音频宿主",
    tray_tooltip: "DacLock · Windows 动态采样率音频宿主",
    group_status: "实时音频链路状态",
    group_devices: "音频设备与默认硬件格式",
    group_mode: "运行模式（默认自动跟随播放器频率并混合虚拟声卡）",
    group_mixer: "混音增益与系统发声闪避",
    group_background: "后台常驻与界面语言",
    label_physical_dac: "物理 DAC：",
    label_virtual_cable: "虚拟声卡：",
    label_default_format: "默认格式：",
    label_language: "界面语言：",
    label_primary_gain: "音乐主音量：",
    label_system_gain: "系统副音量：",
    label_loudness_eq: "系统响度均衡：",
    label_loudness_target: "目标响度：",
    label_loudness_boost: "最大提升：",
    label_loudness_comp: "动态压缩：",
    label_loudness_release: "释放速度：",
    loudness_off: "关闭（默认，虚拟声卡直通）",
    loudness_media: "日常影音（-16 LUFS / +10 dB / 1.8:1）",
    loudness_gaming: "游戏竞技（-13 LUFS / +18 dB / 4.0:1 / 快回弹）",
    loudness_night: "深夜护耳（-20 LUFS / +14 dB / 3.5:1 / 严限幅）",
    loudness_custom: "自定义（手动滑块微调）",
    check_auto_route: "接管时自动将 Windows 默认播放设备切换至虚拟声卡",
    check_ducking: "系统发声时自动闪避压低音乐音量 (-12 dB)",
    check_hide_tray: "不在右下角显示托盘图标（纯后台静默常驻）",
    check_start_minimized: "启动时静默进入后台，不自动弹出控制面板",
    btn_refresh: "刷新设备",
    btn_apply: "应用并接管",
    btn_download_vbcable: "下载 VB-CABLE...",
    btn_check_update: "检查更新",
    btn_hide_to_bg: "隐藏窗口",
    btn_quit_app: "完全退出",
    radio_auto: "自动模式（推荐）：跟随播放器频率，自动混合虚拟声卡声音",
    radio_focus: "专注免打扰：仅输出音乐原码直通，屏蔽系统声音",
    radio_gaming: "安全待机 / 游戏直通：释放独占并还原默认播放设备",
    virtual_none_option: "（未选择 / 安全待机，不拦截系统声音）",
    lang_auto: "跟随系统 (Auto)",
    lang_zh: "简体中文",
    lang_en: "English",
    status_mode_prefix: "运行模式：",
    status_hw_prefix: "硬件独占：",
    status_src_prefix: "当前音源：",
    status_note_prefix: "状态提示：",
    status_init: "正在初始化音频引擎...",
    status_standby_src: "待机（仅转发虚拟声卡系统声音）",
    status_virtual_ready: "虚拟声卡已就绪",
    status_virtual_missing: "未检测到虚拟声卡",
    status_integer_downsample: "（整数分频）",
    status_channels_unit: "声道",
    tray_open_panel: "打开控制面板",
    tray_mode_auto: "自动模式（跟随频率 + 自动混音）",
    tray_mode_focus: "专注免打扰（仅音乐原码）",
    tray_mode_gaming: "安全待机 / 游戏直通",
    tray_hide_icon: "隐藏托盘图标（后台静默常驻）",
    tray_check_update: "检查更新...",
    tray_switch_lang: "Language: English",
    tray_exit: "退出 DacLock（还原默认声卡）",
    note_ready_auto: "自动模式已就绪：已接管物理 DAC 独占与虚拟声卡混音，等待播放器接入。",
    note_missing_virtual: "未检测到虚拟声卡，已进入安全待机（未锁死 DAC），请安装 VB-CABLE。",
    note_applied_active: "设备与格式已生效，自动模式（动态切频 + 虚拟声卡混音）已启动。",
    note_applied_standby: "未选择虚拟声卡，保持安全待机状态（不锁死 DAC）。",
    note_mode_updated: "已切换运行模式。",
    note_rate_failed: "设置默认采样率失败：",
    note_exclusive_failed: "启动独占输出失败：",
    note_device_switch_failed: "切换设备失败：",
    note_render_error: "音频渲染错误：",
    note_hidden_tray_hint: "已隐藏托盘图标并后台常驻，再次运行 daclock.exe 可唤起面板。",
    hide_tray_dialog_title: "已进入后台静默常驻",
    hide_tray_dialog_body: "DacLock 托盘图标已隐藏，音频宿主将继续在后台自动跟随播放器切频并混合虚拟声卡。\n\n如需重新打开控制面板，随时再次运行 daclock.exe 即可唤起。",
    update_dialog_title: "DacLock 检查更新",
    update_up_to_date: "当前已是最新版本",
    update_available_fmt: "发现新版本，是否立即打开下载新版安装器？",
    update_failed_prefix: "检查更新失败：",
    vbcable_dialog_title: "安装虚拟声卡（VB-CABLE）",
    vbcable_dialog_body: "已在浏览器打开 VB-Audio 官方下载页（https://vb-audio.com/Cable/）。\n\n\
安装步骤：\n\
1. 解压 VBCABLE_Driver_Pack 并以管理员身份运行 VBCABLE_Setup_x64.exe；\n\
2. 返回本窗口点击【刷新设备】，在虚拟声卡中选择 CABLE Input；\n\
3. 点击【应用并接管】即可启用动态切频与系统声音共存。",
    err_no_physical_dac: "未找到可用的物理 DAC 播放设备",
    err_startup_failed: "DacLock 启动失败",
};

pub const EN_US: Strings = Strings {
    window_title: "DacLock — Windows Dynamic Sample-Rate Audio Host",
    tray_tooltip: "DacLock · Windows Dynamic Sample-Rate Host",
    group_status: "Live Signal Path",
    group_devices: "Audio Devices & Default Hardware Format",
    group_mode: "Operating Mode (Auto follows player rate & mixes virtual cable)",
    group_mixer: "Mixer Gain & System Ducking",
    group_background: "Background Resident & Language",
    label_physical_dac: "Physical DAC:",
    label_virtual_cable: "Virtual Cable:",
    label_default_format: "Default Format:",
    label_language: "Language:",
    label_primary_gain: "Music Gain:",
    label_system_gain: "System Gain:",
    label_loudness_eq: "Loudness EQ:",
    label_loudness_target: "Target:",
    label_loudness_boost: "Max Boost:",
    label_loudness_comp: "Compress:",
    label_loudness_release: "Release:",
    loudness_off: "Off (Default, Virtual Cable Passthrough)",
    loudness_media: "Media (-16 LUFS / +10 dB / 1.8:1)",
    loudness_gaming: "Gaming (-13 LUFS / +18 dB / 4.0:1 / Fast)",
    loudness_night: "Night Safe (-20 LUFS / +14 dB / 3.5:1)",
    loudness_custom: "Custom (Manual Sliders)",
    check_auto_route: "Automatically switch Windows default playback device to virtual cable",
    check_ducking: "Auto-duck music volume when system audio plays (-12 dB)",
    check_hide_tray: "Hide system tray icon (silent background resident mode)",
    check_start_minimized: "Start silently in background without showing control panel",
    btn_refresh: "Refresh",
    btn_apply: "Apply & Lock",
    btn_download_vbcable: "Get VB-CABLE...",
    btn_check_update: "Updates",
    btn_hide_to_bg: "Hide",
    btn_quit_app: "Quit",
    radio_auto: "Auto Mode (Default): Follow player sample rate & auto-mix virtual cable",
    radio_focus: "Focus Exclusive: Bit-perfect music only, mute system audio",
    radio_gaming: "Standby / Gaming Bypass: Release exclusive lock & restore default device",
    virtual_none_option: "(None / Safe Standby — do not intercept system audio)",
    lang_auto: "Follow System (Auto)",
    lang_zh: "简体中文",
    lang_en: "English",
    status_mode_prefix: "Mode: ",
    status_hw_prefix: "Hardware: ",
    status_src_prefix: "Source: ",
    status_note_prefix: "Status: ",
    status_init: "Initializing audio engine...",
    status_standby_src: "Idle (forwarding virtual cable audio)",
    status_virtual_ready: "Virtual Cable Ready",
    status_virtual_missing: "No Virtual Cable",
    status_integer_downsample: " (integer divisor)",
    status_channels_unit: "ch",
    tray_open_panel: "Open Control Panel",
    tray_mode_auto: "Auto Mode (Follow Rate + Auto Mix)",
    tray_mode_focus: "Focus Exclusive (Music Only)",
    tray_mode_gaming: "Standby / Gaming Bypass",
    tray_hide_icon: "Hide Tray Icon (Run Silently)",
    tray_check_update: "Check for Updates...",
    tray_switch_lang: "切换语言：简体中文",
    tray_exit: "Quit DacLock (Restore Default Device)",
    note_ready_auto: "Auto mode active: exclusive DAC lock & virtual cable mixer ready.",
    note_missing_virtual: "Virtual cable not found; in safe standby. Please install VB-CABLE.",
    note_applied_active: "Devices applied. Auto mode (dynamic rate + virtual cable mix) is active.",
    note_applied_standby: "No virtual cable selected; staying in safe standby.",
    note_mode_updated: "Operating mode updated.",
    note_rate_failed: "Failed to set default sample rate: ",
    note_exclusive_failed: "Failed to start exclusive output: ",
    note_device_switch_failed: "Failed to switch devices: ",
    note_render_error: "Audio render error: ",
    note_hidden_tray_hint: "Tray icon hidden. Launch daclock.exe again anytime to reopen this panel.",
    hide_tray_dialog_title: "Running Silently in Background",
    hide_tray_dialog_body: "The DacLock tray icon is now hidden while the audio host continues \
running silently in the background.\n\n\
To reopen the control panel anytime, simply launch daclock.exe again.",
    update_dialog_title: "DacLock Update Check",
    update_up_to_date: "You are already on the latest version",
    update_available_fmt: "A newer version is available. Download the latest installer now?",
    update_failed_prefix: "Update check failed: ",
    vbcable_dialog_title: "Install Virtual Audio Cable (VB-CABLE)",
    vbcable_dialog_body: "Opened VB-Audio download page (https://vb-audio.com/Cable/).\n\n\
Steps:\n\
1. Extract VBCABLE_Driver_Pack and run VBCABLE_Setup_x64.exe as Administrator;\n\
2. Return here, click Refresh, and select CABLE Input as Virtual Cable;\n\
3. Click Apply & Lock to enable dynamic rate switching with system mixing.",
    err_no_physical_dac: "No usable physical DAC playback endpoint found",
    err_startup_failed: "DacLock Failed to Start",
};

pub fn strings(lang: ResolvedLang) -> &'static Strings {
    match lang {
        ResolvedLang::ZhCn => &ZH_CN,
        ResolvedLang::EnUs => &EN_US,
    }
}

pub fn mode_label(
    lang: ResolvedLang,
    mode: OperatingMode,
    virtual_connected: bool,
) -> &'static str {
    match (lang, mode) {
        (ResolvedLang::ZhCn, OperatingMode::SilentBypassBitPerfect) => "自动模式 · 原码直通",
        (ResolvedLang::ZhCn, OperatingMode::SoftLimitedMixing) => "自动模式 · 软限幅混音",
        (ResolvedLang::ZhCn, OperatingMode::FocusExclusive) => "专注免打扰（仅音乐）",
        (ResolvedLang::ZhCn, OperatingMode::GamingBypass) => {
            if virtual_connected {
                "游戏直通（已释放独占）"
            } else {
                "安全待机（未接管独占）"
            }
        }
        (ResolvedLang::EnUs, OperatingMode::SilentBypassBitPerfect) => "Auto · Bit-Perfect Bypass",
        (ResolvedLang::EnUs, OperatingMode::SoftLimitedMixing) => "Auto · Soft-Limited Mixing",
        (ResolvedLang::EnUs, OperatingMode::FocusExclusive) => "Focus Exclusive (Music Only)",
        (ResolvedLang::EnUs, OperatingMode::GamingBypass) => {
            if virtual_connected {
                "Gaming Bypass (Exclusive Released)"
            } else {
                "Safe Standby (Not Locked)"
            }
        }
    }
}
