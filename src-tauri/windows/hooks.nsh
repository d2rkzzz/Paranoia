; Ask ShellGuard to restore the Windows taskbar before the installer
; replaces or removes Paranoia.exe. A force-killed guard never runs
; its restore, which would strand the taskbar hidden (on uninstall
; nothing would ever sweep it back). No guard running = no-op.
!macro ParanoiaRestoreTaskbar ID
  System::Call 'kernel32::OpenEventW(i 0x0002, i 0, t "Local\ParanoiaShellGuardRestore") i .r0'
  IntCmp $0 0 paranoia_no_guard_${ID}
    System::Call 'kernel32::SetEvent(i r0)'
    System::Call 'kernel32::CloseHandle(i r0)'
    Sleep 2000
  paranoia_no_guard_${ID}:
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro ParanoiaRestoreTaskbar preinstall
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro ParanoiaRestoreTaskbar preuninstall
!macroend
