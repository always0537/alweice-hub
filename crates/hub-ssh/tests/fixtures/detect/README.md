# Recorded `detect_os` output

stdout, byte for byte, recorded on 2026-12-14. The detect line is
`echo hub-detect %OS% $PSHOME` (`RemoteCmd::detect()`).

| File | Where | Run |
| :--- | :--- | :--- |
| `linux_sh.txt` | sshd container (Ubuntu 24.04, dash) | `sh -c '<detect line>'` |
| `linux_ssh_bash.txt` | the same container through ssh | `ssh keyuser@… '<detect line>'` (login shell bash) |
| `windows_cmd.txt` | this machine (Windows 11 build 26300) | `cmd.exe /d /c <detect line>` |
| `windows_powershell.txt` | this machine | `powershell.exe -NoProfile -NonInteractive -Command <detect line>` |
| `linux_uname.txt` | sshd container | `sh -c 'uname -sm'` |
| `windows_build_arch.txt` | this machine | `powershell.exe -NoProfile -NonInteractive -EncodedCommand <[Environment]::OSVersion.Version.Build; $env:PROCESSOR_ARCHITECTURE>` |

No Windows sshd was reachable, so the Windows samples come from the local shells, which expand
the line the same way a Windows sshd's default shell (cmd or PowerShell) does.
