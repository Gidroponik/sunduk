; Sunduk Windows Installer (per-user NSIS script — no UAC required)
Unicode True
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"

!ifndef APP_VERSION
  !define APP_VERSION "0.5.0"
!endif
!ifndef OUT_FILE
  !define OUT_FILE "..\target\release\Sunduk-windows-x64-setup.exe"
!endif

; GNU-toolchain builds can import libwinpthread-1.dll, which Windows does not ship.
; When either binary needs it, bundle it; makensis then fails if the DLL is missing.
!ifndef WINPTHREAD_DLL
  !define WINPTHREAD_DLL "..\target\release\libwinpthread-1.dll"
!endif
!system 'findstr /M /L /C:"libwinpthread-1.dll" "..\target\release\sunduk-desktop.exe" "..\target\release\sunduk.exe"' WINPTHREAD_CHECK
!if ${WINPTHREAD_CHECK} == 0
  !define BUNDLE_WINPTHREAD
!endif

!define APP_NAME "Sunduk"
!define APP_PUBLISHER "Sunduk"
!define APP_EXE "sunduk-desktop.exe"
!define UNINSTALL_REG "Software\Microsoft\Windows\CurrentVersion\Uninstall\Sunduk"

Name "${APP_NAME} ${APP_VERSION}"
OutFile "${OUT_FILE}"
InstallDir "$LOCALAPPDATA\Programs\Sunduk"
InstallDirRegKey HKCU "${UNINSTALL_REG}" "InstallLocation"
RequestExecutionLevel user
SetCompressor /SOLID lzma

!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!define MUI_ABORTWARNING
!define MUI_FINISHPAGE_RUN "$INSTDIR\${APP_EXE}"
!define MUI_FINISHPAGE_RUN_TEXT "$(LAUNCH_TEXT)"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "Russian"

LangString LAUNCH_TEXT ${LANG_ENGLISH} "Launch ${APP_NAME}"
LangString NAME_SecDesktop ${LANG_ENGLISH} "Desktop shortcut"
LangString NAME_SecContext ${LANG_ENGLISH} "Windows Explorer context menu"
LangString NAME_SecTypes ${LANG_ENGLISH} "Open archives in ${APP_NAME}"
LangString DESC_SecCore ${LANG_ENGLISH} "Installs Sunduk Desktop and CLI to your user Programs folder and adds Sunduk to the Start Menu."
LangString DESC_SecDesktop ${LANG_ENGLISH} "Creates a Desktop shortcut for quick access."
LangString DESC_SecContext ${LANG_ENGLISH} "Adds a 'Sunduk' submenu with all commands to the right-click menu of Windows Explorer."
LangString DESC_SecTypes ${LANG_ENGLISH} "ZIP, RAR, 7Z, TAR, GZ, TGZ and ZST files open in Sunduk on a double click."
LangString WINDOWS_ASKS ${LANG_ENGLISH} "At the first double click on an archive, Windows will ask which program to use.$\n$\nChoose ${APP_NAME} there and press Always. It asks once for each type: ZIP, RAR, 7Z and so on."

LangString LAUNCH_TEXT ${LANG_RUSSIAN} "Запустить ${APP_NAME}"
LangString NAME_SecDesktop ${LANG_RUSSIAN} "Ярлык на рабочем столе"
LangString NAME_SecContext ${LANG_RUSSIAN} "Меню Проводника Windows"
LangString NAME_SecTypes ${LANG_RUSSIAN} "Открывать архивы в ${APP_NAME}"
LangString DESC_SecCore ${LANG_RUSSIAN} "Устанавливает Sunduk и консольную версию в папку программ пользователя и добавляет ярлык в меню Пуск."
LangString DESC_SecDesktop ${LANG_RUSSIAN} "Создаёт ярлык на рабочем столе."
LangString DESC_SecContext ${LANG_RUSSIAN} "Добавляет подменю Sunduk в меню правой кнопки мыши в Проводнике."
LangString DESC_SecTypes ${LANG_RUSSIAN} "Файлы ZIP, RAR, 7Z, TAR, GZ, TGZ и ZST открываются в Sunduk двойным щелчком."
LangString WINDOWS_ASKS ${LANG_RUSSIAN} "При первом двойном щелчке по архиву Windows спросит, чем его открыть.$\n$\nВыберите ${APP_NAME} и нажмите «Всегда». Вопрос появится по одному разу для каждого типа: ZIP, RAR, 7Z и так далее."

; Explorer keeps the library of its menu open. Windows still lets it be renamed, so the old one
; moves to the temporary folder, or stays under another name if that folder is on another drive.
; Deleting it at the next restart would need an administrator.
!macro RemoveShellLibrary
  Delete "$INSTDIR\sunduk_shell.dll.old*"
  Delete "$INSTDIR\sunduk_shell.dll"
  ${If} ${FileExists} "$INSTDIR\sunduk_shell.dll"
    System::Call 'kernel32::GetTickCount() i .r9'
    Rename "$INSTDIR\sunduk_shell.dll" "$TEMP\sunduk_shell.dll.old$9"
    ${If} ${FileExists} "$INSTDIR\sunduk_shell.dll"
      Rename "$INSTDIR\sunduk_shell.dll" "$INSTDIR\sunduk_shell.dll.old$9"
    ${EndIf}
  ${EndIf}
  ClearErrors
!macroend

Section "!${APP_NAME} (Core Application)" SecCore
  SectionIn RO

  ; Ensure any previous running instance is closed cleanly before overwriting binaries
  nsExec::ExecToLog 'taskkill /F /IM "${APP_EXE}"'

  SetOutPath "$INSTDIR"
  File "..\target\release\sunduk-desktop.exe"
  File "..\target\release\sunduk.exe"
  !insertmacro RemoveShellLibrary
  File "..\target\release\sunduk_shell.dll"
  !ifdef BUNDLE_WINPTHREAD
    File "/oname=libwinpthread-1.dll" "${WINPTHREAD_DLL}"
  !endif
  File "..\README.md"
  File "..\README.ru.md"
  File "..\LICENSE"
  File "/oname=LICENSE-UnRAR.txt" "..\licenses\UnRAR.txt"

  ; Start Menu shortcuts
  CreateDirectory "$SMPROGRAMS\${APP_NAME}"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
  CreateShortCut "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk" "$INSTDIR\Uninstall.exe"

  ; Notify Windows Shell so taskbar, Start Menu, and Desktop icons refresh immediately
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
  nsExec::ExecToLog 'ie4uinit.exe -show'

  ; Uninstaller + Add/Remove Programs (HKCU)
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayName" "${APP_NAME}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayVersion" "${APP_VERSION}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "Publisher" "${APP_PUBLISHER}"
  WriteRegStr HKCU "${UNINSTALL_REG}" "DisplayIcon" "$INSTDIR\${APP_EXE},0"
  WriteRegStr HKCU "${UNINSTALL_REG}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL_REG}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegDWORD HKCU "${UNINSTALL_REG}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_REG}" "NoRepair" 1

  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINSTALL_REG}" "EstimatedSize" "$0"
SectionEnd

Section "$(NAME_SecDesktop)" SecDesktop
  CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
SectionEnd

Section "$(NAME_SecContext)" SecContext
  nsExec::ExecToLog '"$INSTDIR\${APP_EXE}" explorer-menu on'
SectionEnd

Section "$(NAME_SecTypes)" SecTypes
  ; An update runs silently and must not undo what the user has turned off.
  ${If} ${Silent}
    nsExec::ExecToLog '"$INSTDIR\${APP_EXE}" file-types keep'
    Pop $0
  ${Else}
    nsExec::ExecToLog '"$INSTDIR\${APP_EXE}" file-types on'
    Pop $0
    ${If} $0 == 2
      MessageBox MB_OK|MB_ICONINFORMATION "$(WINDOWS_ASKS)"
    ${EndIf}
  ${EndIf}
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
  !insertmacro MUI_DESCRIPTION_TEXT ${SecCore} $(DESC_SecCore)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecDesktop} $(DESC_SecDesktop)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecContext} $(DESC_SecContext)
  !insertmacro MUI_DESCRIPTION_TEXT ${SecTypes} $(DESC_SecTypes)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
  nsExec::ExecToLog 'taskkill /F /IM "${APP_EXE}"'
  nsExec::ExecToLog '"$INSTDIR\${APP_EXE}" explorer-menu off'
  nsExec::ExecToLog '"$INSTDIR\${APP_EXE}" file-types off'

  Delete "$DESKTOP\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
  Delete "$SMPROGRAMS\${APP_NAME}\Uninstall ${APP_NAME}.lnk"
  RMDir "$SMPROGRAMS\${APP_NAME}"

  Delete "$INSTDIR\sunduk-desktop.exe"
  Delete "$INSTDIR\sunduk.exe"
  !insertmacro RemoveShellLibrary
  Delete "$INSTDIR\libwinpthread-1.dll"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\README.ru.md"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\LICENSE-UnRAR.txt"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"

  DeleteRegKey HKCU "${UNINSTALL_REG}"
SectionEnd
