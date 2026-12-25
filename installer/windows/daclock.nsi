Unicode True
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "0.2.2"
!endif
!ifndef STAGE_DIR
  !define STAGE_DIR "..\..\dist\installer-stage"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "..\..\dist\release\DacLock-${APP_VERSION}-windows-x64-setup.exe"
!endif
!ifndef ICON_PATH
  !define ICON_PATH "..\..\assets\daclock.ico"
!endif
!ifndef EMBED_VBCABLE
  !define EMBED_VBCABLE "1"
!endif

Name "DacLock ${APP_VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$PROGRAMFILES64\DacLock"
InstallDirRegKey HKLM "Software\DacLock" "InstallDir"
RequestExecutionLevel admin
SetCompressor zlib

!define MUI_ICON "${ICON_PATH}"
!define MUI_UNICON "${ICON_PATH}"
!define MUI_ABORTWARNING
!define MUI_COMPONENTSPAGE_SMALLDESC
!define MUI_FINISHPAGE_RUN "$INSTDIR\daclock.exe"
!define MUI_FINISHPAGE_RUN_TEXT "立即启动 DacLock / Launch DacLock now"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"

!macro KillProcessByName EXE_NAME
  Push $0
  Push $1
  Push $2
  Push $3
  Push $4
  Push $5
  System::Call 'kernel32::CreateToolhelp32Snapshot(i 2, i 0) p.r0'
  ${If} $0 != -1
    System::Call '*(i 556, i 0, i 0, p 0, i 0, i 0, i 0, i 0, i 0, &w260 "") p.r1'
    System::Call 'kernel32::Process32FirstW(p r0, p r1) i.r2'
    ${While} $2 != 0
      System::Call '*$1(i, i, i.r3, p, i, i, i, i, i, &w260 .r4)'
      ${If} $4 == "${EXE_NAME}"
        System::Call 'kernel32::OpenProcess(i 0x00100001, i 0, i r3) p.r5'
        ${If} $5 != 0
          System::Call 'kernel32::TerminateProcess(p r5, i 0)'
          System::Call 'kernel32::WaitForSingleObject(p r5, i 2000)'
          System::Call 'kernel32::CloseHandle(p r5)'
        ${EndIf}
      ${EndIf}
      System::Call 'kernel32::Process32NextW(p r0, p r1) i.r2'
    ${EndWhile}
    System::Free $1
    System::Call 'kernel32::CloseHandle(p r0)'
  ${EndIf}
  Pop $5
  Pop $4
  Pop $3
  Pop $2
  Pop $1
  Pop $0
!macroend

Section "DacLock 音频宿主主程序 / Core Host (Required)" SecCore
  SectionIn RO
  ClearErrors
  ReadRegStr $0 HKLM "Software\DacLock" "Version"
  ${If} $0 != ""
    DetailPrint "检测到已安装版本 DacLock $0，正在升级至 ${APP_VERSION}..."
  ${EndIf}

  !insertmacro KillProcessByName "daclock.exe"

  SetOutPath "$INSTDIR"
  File "${STAGE_DIR}\daclock.exe"
  File "${STAGE_DIR}\LICENSE"

  CreateDirectory "$SMPROGRAMS\DacLock"
  CreateShortcut "$SMPROGRAMS\DacLock\DacLock.lnk" "$INSTDIR\daclock.exe" "" "$INSTDIR\daclock.exe" 0
  CreateShortcut "$SMPROGRAMS\DacLock\Uninstall DacLock.lnk" "$INSTDIR\Uninstall.exe"

  WriteRegStr HKLM "Software\DacLock" "InstallDir" "$INSTDIR"
  WriteRegStr HKLM "Software\DacLock" "Version" "${APP_VERSION}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DacLock" "DisplayName" "DacLock"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DacLock" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DacLock" "Publisher" "DacLock"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DacLock" "DisplayIcon" "$INSTDIR\daclock.exe"
  WriteRegStr HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DacLock" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DacLock" "NoModify" 1
  WriteRegDWORD HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DacLock" "NoRepair" 1

  WriteUninstaller "$INSTDIR\Uninstall.exe"
  IfSilent 0 +2
    ExecShell "" "$INSTDIR\daclock.exe" "--background"
SectionEnd

Section "开机自启（静默后台常驻）/ Start with Windows (Background)" SecAutoStart
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DacLock" '"$INSTDIR\daclock.exe" --background'
SectionEnd

!if "${EMBED_VBCABLE}" == "1"
Section "VB-Cable 虚拟声卡驱动 / Virtual Cable Driver" SecVirtualAudio
  ClearErrors
  ReadRegStr $0 HKLM "SYSTEM\CurrentControlSet\Services\VBAudioVACWDM" "ImagePath"
  ${If} $0 != ""
    DetailPrint "VB-Cable 已安装，跳过重复部署 / VB-Cable already installed."
  ${Else}
    DetailPrint "正在离线部署 VB-Cable 虚拟声卡驱动..."
    InitPluginsDir
    SetOutPath "$PLUGINSDIR\vbcable"
    File /r "${STAGE_DIR}\drivers\vbcable\*.*"
    nsExec::ExecToLog '"$PLUGINSDIR\vbcable\VBCABLE_Setup_x64.exe" -i -h'
  ${EndIf}
SectionEnd
!endif

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecCore} "安装或覆盖升级 DacLock 动态采样率音频宿主，并注册开始菜单与卸载入口。"
  !insertmacro MUI_DESCRIPTION_TEXT ${SecAutoStart} "登录 Windows 后自动在后台静默启动 DacLock，不弹出控制面板窗口。"
!if "${EMBED_VBCABLE}" == "1"
  !insertmacro MUI_DESCRIPTION_TEXT ${SecVirtualAudio} "离线内置 VB-Cable 虚拟声卡驱动；系统已安装时自动跳过。"
!endif
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  !insertmacro KillProcessByName "daclock.exe"

  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "DacLock"
  Delete "$SMPROGRAMS\DacLock\DacLock.lnk"
  Delete "$SMPROGRAMS\DacLock\Uninstall DacLock.lnk"
  RMDir "$SMPROGRAMS\DacLock"
  Delete "$INSTDIR\daclock.exe"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  DeleteRegKey HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\DacLock"
  DeleteRegKey HKLM "Software\DacLock"
SectionEnd
