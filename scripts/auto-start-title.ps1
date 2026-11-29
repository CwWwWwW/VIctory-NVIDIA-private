# Starts watching for the title's start screen and presses a real Enter key on it.
#
# The title comes up at 30 fps with a few draws a frame and does not start until Enter is pressed
# once. Pressing it from a background process is not enough: the window has no keyboard focus and
# the title reads the keyboard state, not window messages. This script finds the game window,
# forces it to the foreground (AttachThreadInput, which works where SetForegroundWindow alone is
# refused), presses Enter with keybd_event, and stops when the world is reached: the window title
# reports draws a frame, and 200 or more for 30 seconds means the title is running.
#
# Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\auto-start-title.ps1
#   powershell -ExecutionPolicy Bypass -File scripts\auto-start-title.ps1 -Exe .\victory.exe -GameArgs @('play','D:\Games\MyDump\game_scarlett_master.exe')
#
# It writes what it did to the log (temp folder by default). Verified on the RTX 5050 Laptop,
# 2026-11-30: four presses took the title from 7 draws a frame to the world at 3,337.
param(
    [string]$Exe,
    [string[]]$GameArgs,
    [string]$ProcessName = 'victory',
    [string]$Log = (Join-Path ([System.IO.Path]::GetTempPath()) 'victory-auto-start.log'),
    [int]$MaxPresses = 20,
    [int]$MaxSeconds = 1800
)
Add-Type -Namespace Win32 -Name Native -MemberDefinition @'
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
[DllImport("user32.dll")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);
[DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);
[DllImport("user32.dll")] public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
'@
function Write-Log([string]$line) {
    $stamp = (Get-Date).ToString('HH:mm:ss')
    Add-Content -LiteralPath $Log -Value ($stamp + ' ' + $line) -Encoding UTF8
}
function Focus-Game([IntPtr]$h) {
    [Win32.Native]::ShowWindow($h, 9) | Out-Null
    $fg = [Win32.Native]::GetForegroundWindow()
    $fgPid = 0
    $fgThread = [Win32.Native]::GetWindowThreadProcessId($fg, [ref]$fgPid)
    $ourThread = [Win32.Native]::GetCurrentThreadId()
    [Win32.Native]::AttachThreadInput($ourThread, $fgThread, $true) | Out-Null
    $ok = [Win32.Native]::SetForegroundWindow($h)
    [Win32.Native]::AttachThreadInput($ourThread, $fgThread, $false) | Out-Null
    return $ok
}
function Press-Enter {
    [Win32.Native]::keybd_event(0x0D, 0x1C, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 90
    [Win32.Native]::keybd_event(0x0D, 0x1C, 2, [UIntPtr]::Zero)
}
if ($Exe) {
    $start = @{ FilePath = $Exe }
    if ($GameArgs) { $start.ArgumentList = $GameArgs }
    Start-Process @start
    Start-Sleep -Seconds 2
}
Write-Log 'watching for the start screen'
$started = Get-Date
$presses = 0
$sawWorld = $false
$worldAt = $null
while (((Get-Date) - $started).TotalSeconds -lt $MaxSeconds) {
    $p = Get-Process -Name $ProcessName -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $p) {
        Write-Log ('no ' + $ProcessName + ' process: nothing to start')
        break
    }
    $h = $p.MainWindowHandle
    if ($h -eq 0 -or -not [Win32.Native]::IsWindowVisible($h)) {
        Start-Sleep -Milliseconds 500
        continue
    }
    $title = $p.MainWindowTitle
    $draws = -1
    if ($title -match '(\d+) draws/frame') { $draws = [int]$Matches[1] }
    if ($draws -ge 200) {
        if (-not $sawWorld) { $sawWorld = $true; $worldAt = Get-Date }
        if (((Get-Date) - $worldAt).TotalSeconds -gt 30) {
            Write-Log ('world reached with ' + $draws + ' draws/frame after ' + $presses + ' Enter presses')
            break
        }
    } elseif ($draws -ge 0 -and $presses -lt $MaxPresses) {
        $focused = Focus-Game $h
        Start-Sleep -Milliseconds 300
        Press-Enter
        $presses++
        Write-Log ('start screen (' + $draws + ' draws/frame), focus=' + $focused + ', Enter press #' + $presses)
        Start-Sleep -Seconds 3
        continue
    }
    Start-Sleep -Seconds 2
}
Write-Log ('done: presses=' + $presses + ' world=' + $sawWorld)
