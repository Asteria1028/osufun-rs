; The installer is per-user. Its files are deliberately separate from player data.
Unicode true
RequestExecutionLevel user
ManifestDPIAware true
SetCompressor /SOLID lzma
SetCompressorDictSize 32
SetDatablockOptimize on
CRCCheck force

!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"
!include "WordFunc.nsh"
!include "Sections.nsh"

!define PRODUCT "osu!fun"
!define SITE "https://github.com/Asteria1028/osufun-rs"
!ifdef TEST_ID
    ; Only test builds use these separate shell folders and HKCU namespace.
    !define APP_KEY "Software\osuFunSetupTest-${TEST_ID}\Uninstall"
    !define RUN_KEY "Software\osuFunSetupTest-${TEST_ID}\Run"
    !define MENU "${TEST_ROOT}\Start"
    !define DESK "${TEST_ROOT}\Desktop"
    InstallDir "${TEST_ROOT}\Application"
!else
    !define APP_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\osuFun"
    !define RUN_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
    !define MENU "$SMPROGRAMS"
    !define DESK "$DESKTOP"
    InstallDir "$LOCALAPPDATA\Programs\osuFun"
!endif

Name "${PRODUCT}"
OutFile "${OUTPUT}"
BrandingText "osu!fun   /   ${VERSION}   •   Windows x64"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "osu!fun"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "Asteria1028"
VIAddVersionKey "FileDescription" "osu!fun Windows x64 安装程序"
VIAddVersionKey "LegalCopyright" "osu!fun contributors"
ShowInstDetails nevershow
ShowUninstDetails nevershow

!define MUI_ICON "${ROOT}\assets\osufun.ico"
!define MUI_UNICON "${ROOT}\assets\osufun.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "${ART}"
!define MUI_UNWELCOMEFINISHPAGE_BITMAP "${ART}"
!define MUI_BGCOLOR "191a24"
!define MUI_TEXTCOLOR "f6f5fc"
!define MUI_INSTFILESPAGE_COLORS "F698BC 191A24"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "欢迎安装 osu!fun"
!define MUI_WELCOMEPAGE_TEXT "为 osu!lazer 浏览和下载谱面，查看本机成绩与 PP，还可以测试手速。$\r$\n$\r$\n本程序仅为当前 Windows 用户安装。已有的收藏、下载记录和设置会继续保留。$\r$\n$\r$\n更新前请完全退出 osu!fun，包括托盘中的程序。"
!insertmacro MUI_PAGE_WELCOME
!define MUI_COMPONENTSPAGE_NODESC
!insertmacro MUI_PAGE_COMPONENTS
!define MUI_DIRECTORYPAGE_TEXT_TOP "请选择空文件夹。默认位置无需管理员权限，请勿选择游戏目录或谱面下载目录。"
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipUpgradeDirectory
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE ValidateDestination
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "osu!fun 安装完成"
!define MUI_FINISHPAGE_TEXT "从开始菜单即可打开 osu!fun。$\r$\n$\r$\n首次启动会自动检测 osu!lazer。使用官方 PP 计算器需要 .NET 10 x64 运行时，其他功能可以直接使用。"
!define MUI_FINISHPAGE_RUN "$INSTDIR\osufun.exe"
!define MUI_FINISHPAGE_RUN_TEXT "现在启动 osu!fun"
!insertmacro MUI_PAGE_FINISH

!define MUI_UNCONFIRMPAGE_TEXT_TOP "卸载将移除 osu!fun 程序和安装时创建的快捷方式。收藏、下载记录、设置、缓存和游戏数据均会保留。$\r$\n$\r$\n请先完全退出 osu!fun。"
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_UNPAGE_FINISH
!insertmacro MUI_LANGUAGE "SimpChinese"

Var Previous
Var MenuOwned
Var DesktopOwned

!macro CheckNotRunning Prefix
Function ${Prefix}CheckNotRunning
    IfFileExists "$INSTDIR\osufun.exe" 0 done
    ; A sharing violation must stop the operation before any file changes.
    System::Call 'kernel32::CreateFileW(w "$INSTDIR\osufun.exe", i 0x40000000, i 0, p 0, i 3, i 0, p 0) p .r0'
    ${If} $0 == -1
        MessageBox MB_OK|MB_ICONEXCLAMATION "无法更新文件。请完全退出 osu!fun，检查目录权限后再试。" /SD IDOK
        SetErrorLevel 2
        Abort
    ${EndIf}
    System::Call 'kernel32::CloseHandle(p r0)'
    done:
FunctionEnd
!macroend
!insertmacro CheckNotRunning ""
!insertmacro CheckNotRunning "un."

Function SkipUpgradeDirectory
    ${If} $Previous != ""
        Abort
    ${EndIf}
FunctionEnd

Function ValidateDestination
    ${If} $Previous != ""
        StrCpy $INSTDIR "$Previous"
        Return
    ${EndIf}
    FindFirst $0 $1 "$INSTDIR\*"
    loop:
        StrCmp $1 "" done
        StrCmp $1 "." next
        StrCmp $1 ".." next
        FindClose $0
        MessageBox MB_OK|MB_ICONEXCLAMATION "该位置已有文件，请选择单独的空文件夹。" /SD IDOK
        SetErrorLevel 3
        Abort
    next:
        FindNext $0 $1
        Goto loop
    done:
        FindClose $0
        ClearErrors
FunctionEnd

Section "osu!fun 主程序与开始菜单快捷方式" Main
    SectionIn RO
    Call ValidateDestination
    Call CheckNotRunning
    SetOutPath "$INSTDIR"
    SetOverwrite on
    File "${PAYLOAD}\osufun.exe"
    File "${ROOT}\README.md"
    File "${ROOT}\LICENSE"
    File "${ROOT}\NOTICE.md"
    File /oname=使用说明.txt "${ROOT}\osuFun-${VERSION}-使用说明.txt"
    File "${ROOT}\LICENSE-LUCIDE"
    File "${PAYLOAD}\THIRD-PARTY-NOTICES.txt"
    File /oname=LICENSE-NSIS.txt "${NSISDIR}\COPYING"
    WriteUninstaller "$INSTDIR\Uninstall.exe"

    IfFileExists "${MENU}\osu!fun.lnk" menu_done 0
    CreateShortcut "${MENU}\osu!fun.lnk" "$INSTDIR\osufun.exe"
    StrCpy $MenuOwned "1"
    menu_done:

    WriteRegStr HKCU "${APP_KEY}" "DisplayName" "osu!fun"
    WriteRegStr HKCU "${APP_KEY}" "Publisher" "Asteria1028"
    WriteRegStr HKCU "${APP_KEY}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${APP_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${APP_KEY}" "DisplayIcon" "$INSTDIR\osufun.exe,0"
    WriteRegStr HKCU "${APP_KEY}" "URLInfoAbout" "${SITE}"
    WriteRegStr HKCU "${APP_KEY}" "HelpLink" "${SITE}/issues"
    WriteRegStr HKCU "${APP_KEY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegStr HKCU "${APP_KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
    WriteRegDWORD HKCU "${APP_KEY}" "EstimatedSize" ${SIZE_KB}
    WriteRegDWORD HKCU "${APP_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${APP_KEY}" "NoRepair" 1
    WriteRegStr HKCU "${APP_KEY}" "MenuOwned" "$MenuOwned"
SectionEnd

Section /o "创建桌面快捷方式" Desktop
    IfFileExists "${DESK}\osu!fun.lnk" desktop_done 0
    CreateShortcut "${DESK}\osu!fun.lnk" "$INSTDIR\osufun.exe"
    StrCpy $DesktopOwned "1"
    desktop_done:
SectionEnd

Section -Finish
    ${IfNot} ${SectionIsSelected} ${Desktop}
    ${AndIf} $DesktopOwned == "1"
        Delete "${DESK}\osu!fun.lnk"
        StrCpy $DesktopOwned "0"
    ${EndIf}
    WriteRegStr HKCU "${APP_KEY}" "DesktopOwned" "$DesktopOwned"
    SetErrorLevel 0
SectionEnd

Function .onInit
    ${IfNot} ${RunningX64}
    ${OrIfNot} ${AtLeastWin10}
        MessageBox MB_OK|MB_ICONSTOP "需要 64 位 Windows 10 或更高版本。" /SD IDOK
        SetErrorLevel 4
        Abort
    ${EndIf}
    SetShellVarContext current
    SetRegView 64
    ReadRegStr $Previous HKCU "${APP_KEY}" "InstallLocation"
    ${If} $Previous != ""
        StrCpy $INSTDIR "$Previous"
        ReadRegStr $0 HKCU "${APP_KEY}" "DisplayVersion"
        ${VersionCompare} "$0" "${VERSION}" $1
        ${If} $1 == 1
            MessageBox MB_OK|MB_ICONEXCLAMATION "当前已安装更高版本。请使用最新的安装包。" /SD IDOK
            SetErrorLevel 5
            Abort
        ${EndIf}
        ReadRegStr $MenuOwned HKCU "${APP_KEY}" "MenuOwned"
        ReadRegStr $DesktopOwned HKCU "${APP_KEY}" "DesktopOwned"
        ${If} $DesktopOwned == "1"
            !insertmacro SelectSection ${Desktop}
        ${EndIf}
    ${EndIf}
    !ifdef TEST_ID
        !insertmacro SelectSection ${Desktop}
    !endif
FunctionEnd

Section "Uninstall"
    SetShellVarContext current
    SetRegView 64
    ReadRegStr $0 HKCU "${APP_KEY}" "InstallLocation"
    ${If} $0 != "$INSTDIR"
        MessageBox MB_OK|MB_ICONSTOP "安装位置不匹配，已停止卸载。" /SD IDOK
        SetErrorLevel 6
        Abort
    ${EndIf}
    Call un.CheckNotRunning
    ClearErrors
    Delete "$INSTDIR\osufun.exe"
    IfErrors 0 +3
        SetErrorLevel 2
        Abort
    ReadRegStr $0 HKCU "${APP_KEY}" "MenuOwned"
    ${If} $0 == "1"
        Delete "${MENU}\osu!fun.lnk"
    ${EndIf}
    ReadRegStr $0 HKCU "${APP_KEY}" "DesktopOwned"
    ${If} $0 == "1"
        Delete "${DESK}\osu!fun.lnk"
    ${EndIf}
    ReadRegStr $0 HKCU "${RUN_KEY}" "osuFun"
    ${If} $0 == '"$INSTDIR\osufun.exe"'
        DeleteRegValue HKCU "${RUN_KEY}" "osuFun"
    ${EndIf}
    DeleteRegKey HKCU "${APP_KEY}"
    Delete "$INSTDIR\README.md"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\NOTICE.md"
    Delete "$INSTDIR\使用说明.txt"
    Delete "$INSTDIR\LICENSE-LUCIDE"
    Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
    Delete "$INSTDIR\LICENSE-NSIS.txt"
    Delete "$INSTDIR\Uninstall.exe"
    SetOutPath "$TEMP"
    RMDir "$INSTDIR"
    SetErrorLevel 0
SectionEnd
