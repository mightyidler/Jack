!include "WinMessages.nsh"

; JACK's hidden host handles WM_CLOSE even when the settings window is gone.
; Hold a process handle until the worker has flushed settings and exited.
!macro CloseJackHost Class
  FindWindow $0 "${Class}" "JACK"
  ${If} $0 != 0
    System::Call 'user32::GetWindowThreadProcessId(p r0, *i .r1) i.r2'
    StrCmp $2 0 closeFailed
    ; SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION
    System::Call 'kernel32::OpenProcess(i 0x101000, i 0, i r1) p.r2'
    StrCmp $2 0 closeFailed
    System::Call 'kernel32::QueryFullProcessImageNameW(p r2, i 0, w .r3, *i ${NSIS_MAX_STRLEN}) i.r4'
    ${If} $4 == 0
      System::Call 'kernel32::CloseHandle(p r2)'
      Goto closeFailed
    ${EndIf}
    ; Ignore copies running from other directories.
    ${If} $3 == "$INSTDIR\JACK.exe"
      System::Call 'user32::PostMessageW(p r0, i ${WM_CLOSE}, p 0, p 0)'
      System::Call 'kernel32::WaitForSingleObject(p r2, i 10000) i.r4'
      System::Call 'kernel32::CloseHandle(p r2)'
      ${If} $4 != 0
        Goto closeFailed
      ${EndIf}
    ${Else}
      System::Call 'kernel32::CloseHandle(p r2)'
    ${EndIf}
  ${EndIf}
!macroend

!macro CloseJack
  !insertmacro CloseJackHost "JACK.Tray"
  !insertmacro CloseJackHost "JACK.Observe"
  !insertmacro CloseJackHost "JACK.Preview"
  Goto closeDone
  closeFailed:
    MessageBox MB_OK|MB_ICONEXCLAMATION "JACK를 자동으로 종료할 수 없습니다.$\r$\nJACK could not be closed automatically." /SD IDOK
    SetErrorLevel 2
    Abort
  closeDone:
!macroend
