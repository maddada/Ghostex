# How does the newer Notepad behave when a file is opened while it already runs? Only looks at its own files
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class W { public delegate bool P(IntPtr h, IntPtr l);
[DllImport("user32.dll")] public static extern bool EnumWindows(P p, IntPtr l);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h,int c);
[DllImport("user32.dll")] public static extern void keybd_event(byte k,byte s,uint f,IntPtr e);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint f,int x,int y,uint d,IntPtr e);
[StructLayout(LayoutKind.Sequential)] public struct R { public int l,t,r,b; }
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,uint m,IntPtr w,IntPtr l);
[DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
[DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
public static List<string> All(){ var r=new List<string>(); EnumWindows((h,l)=>{ if(IsWindowVisible(h)){ uint p; GetWindowThreadProcessId(h,out p); var t=new StringBuilder(400); GetWindowText(h,t,400); var c=new StringBuilder(200); GetClassName(h,c,200); r.Add(h+"|"+p+"|"+c+"|"+t);} return true; }, IntPtr.Zero); return r; } }
"@
$clock=[Diagnostics.Stopwatch]::StartNew(); $D='C:\look'; New-Item -ItemType Directory -Force $D | Out-Null
function Say($t){ "[{0,5:n1}] {1}" -f $clock.Elapsed.TotalSeconds,$t }
function Wins { $ids=@(Get-Process notepad -ErrorAction SilentlyContinue).Id; [W]::All() | Where-Object { $ids -contains [int]($_.Split('|')[1]) } }
function Tabs { foreach($w in Wins){ $h=[IntPtr][long]$w.Split('|')[0]; if($w.Split('|')[2] -ne 'Notepad'){ continue }
  $t0=$clock.ElapsedMilliseconds; $e=[Windows.Automation.AutomationElement]::FromHandle($h)
  $c=New-Object Windows.Automation.PropertyCondition([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::TabItem)
  $e.FindAll([Windows.Automation.TreeScope]::Descendants,$c) | ForEach-Object { "      tab: [$($_.Current.Name)] help [$($_.Current.HelpText)] status [$($_.Current.ItemStatus)] id [$($_.Current.AutomationId)]" }; "      (tabs read in $($clock.ElapsedMilliseconds-$t0) ms)" } }
$n=0; function Show($t){ Say $t; "      processes: " + ((Get-CimInstance Win32_Process -Filter "Name like '%otepad%'" | ForEach-Object { "$($_.ProcessId) parent $($_.ParentProcessId) $($_.ExecutablePath)" }) -join '; '); Wins | ForEach-Object { "      window: $_" }; Tabs
  $script:n++; $b=New-Object Drawing.Bitmap 1024,768; $g=[Drawing.Graphics]::FromImage($b); try { $g.CopyFromScreen(0,0,0,0,$b.Size); $b.Save("$D\$script:n.png") } catch { "      no picture: $_" } }
function Main { [IntPtr][long](Wins | Where-Object { $_.Split('|')[2] -eq 'Notepad' } | Select-Object -First 1).Split('|')[0] }
function Click { Get-Process StartMenuExperienceHost,SearchHost -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 700; [void][W]::SetForegroundWindow((Main)); $r=New-Object W+R; [void][W]::GetWindowRect((Main),[ref]$r); [void][W]::SetCursorPos($r.l+300,$r.t+300); [W]::mouse_event(2,0,0,0,[IntPtr]::Zero); [W]::mouse_event(4,0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 400 }
function Keys($k){ [Windows.Forms.SendKeys]::SendWait($k); Start-Sleep -Milliseconds 1200 }
$E='C:\harness\release\harness.exe'; $runs=@{}
# one `ghostex prompt-editor` in its own console, as an agent would start it
function Agent($n,$quick,$shell,$node){ $f="$D\$n.md"; Set-Content $f "text $n"; $env:QUICK=$quick; $env:SHELL_EXE=$shell; if(-not $shell){ Remove-Item Env:SHELL_EXE -ErrorAction SilentlyContinue }
  $p=if($node){ $x=@((Resolve-Path .\agent.js).Path,$E,$f); if($node -eq 'raw'){ $x+='raw' }; Start-Process (Get-Command node.exe).Source -ArgumentList $x -PassThru } else { Start-Process $E -ArgumentList 'prompt-editor',$f -PassThru }; $null=$p.Handle; $runs[$n]=$p; $env:QUICK=$null; $env:SHELL_EXE=$null; Start-Sleep 6; State "call for $n" }
function State($t){ Say $t; $runs.Keys | Sort-Object | ForEach-Object { "      $($_): file [$((Get-Content -Raw "$D\$_.md").Trim())], agent " + $(if($runs[$_].HasExited){ "GOES ON, code $($runs[$_].ExitCode)" } else { 'waits' }) }; Wins | Where-Object { $_.Split('|')[2] -eq 'Notepad' } | ForEach-Object { "      window: $_" } }
function Write-In($t){ Click; Keys "^{HOME}$t " }
function CloseWindow { [void][W]::PostMessage((Main),0x10,[IntPtr]::Zero,[IntPtr]::Zero); Start-Sleep 4 }
function ToConsole($k){ $w=[W]::All() | Where-Object { $_ -like '*harness.exe*' -or $_ -like '*VIM*' -or $_ -like '*node.exe*' } | Select-Object -First 1; "      console: $w"; if($w){ [W]::keybd_event(0x12,0,0,[IntPtr]::Zero); [W]::keybd_event(0x12,0,2,[IntPtr]::Zero); [void][W]::SetForegroundWindow([IntPtr][long]$w.Split('|')[0]); Start-Sleep -Milliseconds 500; $script:n++; $b=New-Object Drawing.Bitmap 1024,768; $g=[Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0,0,0,0,$b.Size); $b.Save("$D\$script:n.png"); Keys $k; Start-Sleep 4 } }
function Open($f){ $s=$clock.Elapsed.TotalSeconds; $p=Start-Process notepad.exe -ArgumentList "`"$f`"" -PassThru; $null=$p.Handle; if($p.WaitForExit(6000)){ Say "start of $(Split-Path -Leaf $f) ENDED after $([math]::Round($clock.Elapsed.TotalSeconds-$s,2)) s, code $($p.ExitCode)" } else { Say "start of $(Split-Path -Leaf $f) still runs after 6 s, pid $($p.Id)" } }
# a fresh sign-in: wait for the newer Notepad to be set up, and close the first-run page that covers the screen
for($i=0;$i -lt 120 -and -not (Test-Path "$env:LOCALAPPDATA\Microsoft\WindowsApps\notepad.exe");$i++){ Start-Sleep 1 }
Say "notepad alias there: $(Test-Path "$env:LOCALAPPDATA\Microsoft\WindowsApps\notepad.exe")"
Get-Process WWAHost,UserOOBEBroker,CloudExperienceHost* -ErrorAction SilentlyContinue | ForEach-Object { "      closing $($_.ProcessName)"; Stop-Process -Id $_.Id -Force }; Start-Sleep 3
Set-Content "$D\warm.md" 'warm'; for($i=0;$i -lt 8;$i++){ $p=Start-Process notepad.exe -ArgumentList "$D\warm.md" -PassThru; Start-Sleep 4; $new=@(Get-Process notepad -ErrorAction SilentlyContinue | Where-Object Path -like '*WindowsApps*'); if($new){ break }; Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force }
Show "newer Notepad up after $i tries"; Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2

Copy-Item C:\harness\release\harness.exe C:\harness\release\ghostex.exe
$H='C:\harness\release\host.exe'; Get-CimInstance Win32_Process -Filter "Name='wsl.exe' or Name='WindowsTerminal.exe'" | ForEach-Object { "      foreign: $($_.Name) [$($_.CommandLine)] parent $((Get-Process -Id $_.ParentProcessId -ErrorAction SilentlyContinue).ProcessName)" }
$k='HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\wsl.exe'; New-Item -Force $k | Out-Null; Set-ItemProperty $k Debugger "$H none"; Get-Process wsl,WindowsTerminal -ErrorAction SilentlyContinue | Stop-Process -Force
 Register-ScheduledTask -TaskName rye-broker -Force -Action (New-ScheduledTaskAction -Execute $H -Argument broker) -Principal (New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive) | Out-Null; Start-ScheduledTask -TaskName rye-broker; Start-Sleep 2; $broker=Get-Process host | Select-Object -First 1; "      helper: $($broker.Id) session $($broker.SessionId), mine $((Get-Process -Id $PID).SessionId)"; $hostp=Start-Process $H -PassThru; Start-Sleep 2
function Front { $f=[string][W]::GetForegroundWindow(); $l=[W]::All() | Where-Object { $_.Split('|')[0] -eq $f } | Select-Object -First 1; if($l){ $l + '|' + (Get-Process -Id ([int]$l.Split('|')[1]) -ErrorAction SilentlyContinue).Path } else { "none $f" } }
function HostFront { Get-Process StartMenuExperienceHost,SearchHost,wsl,WindowsTerminal -ErrorAction SilentlyContinue | Stop-Process -Force; $h=[IntPtr][long](([W]::All() | Where-Object { $_ -like '*|RyeHost|*' } | Select-Object -First 1).Split('|')[0])
  for($i=0;$i -lt 5 -and [W]::GetForegroundWindow() -ne $h;$i++){ [W]::keybd_event(0x12,0,0,[IntPtr]::Zero); [W]::keybd_event(0x12,0,2,[IntPtr]::Zero); [void][W]::SetForegroundWindow($h); Start-Sleep -Milliseconds 600 } 
  if([W]::GetForegroundWindow() -ne $h){ return $false }; [void][W]::SetCursorPos(500,400); [W]::mouse_event(2,0,0,0,[IntPtr]::Zero); [W]::mouse_event(4,0,0,0,[IntPtr]::Zero); Start-Sleep -Milliseconds 400; [W]::GetForegroundWindow() -eq $h }
# <file word> <key> <expected: notepad | host> [twice]
function Case($n,$key,$want,$twice,$text){ $f="$D\rye-$n.md"; Set-Content -LiteralPath $f -Value "text $n"; Set-Content -LiteralPath "$D\next.txt" -Value $f; if((Get-Content "$D\next.txt") -ne $f){ Say "NOT TRIED $n, the file name is not there"; return } $before=@(Get-Content "$D\front.log" -ErrorAction SilentlyContinue).Count
  if(-not (HostFront)){ Say "NOT TRIED $n, in front: $(Front)"; return }
  "      open before: " + ((Wins | Where-Object { $_.Split('|')[2] -eq 'Notepad' }) -join ' ; ')
  [Windows.Forms.SendKeys]::SendWait($key); if($twice){ Start-Sleep -Milliseconds 500; [Windows.Forms.SendKeys]::SendWait($key) }; Start-Sleep 8; $now=Front
  $is=if($now -like "*|Notepad|*rye-$n*WindowsApps*"){ 'notepad' } elseif($now -like '*|RyeHost|*'){ 'host' } elseif($now -like '*\charmap.exe'){ 'charmap' } else { 'other' }
  Say "$(if($is -eq $want){'PASS'}else{'FAIL'})  $text"; "      in front: $now"; "      log: " + ((Get-Content "$D\front.log" -ErrorAction SilentlyContinue | Select-Object -Skip $before) -join ' ; ')
  Wins | Where-Object { $_.Split('|')[2] -eq 'Notepad' } | ForEach-Object { "      window: $_" }
  $script:n++; $b=New-Object Drawing.Bitmap 1024,768; $g=[Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0,0,0,0,$b.Size); $b.Save("$D\$script:n-$n.png") }
Say (Get-Content "$D\lock.txt")
function NoNotepad { Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2 }
function NoCharmap { Get-Process charmap -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2 }
foreach($r in 1,2){ if($r -eq 2){ Set-Content "$D\lock-on" 1 }; Say "== round $r$(if($r -eq 2){', front locked at the key'})"
Case "classic-n$r" '^n' 'host' $false 'ordinary program (Character Map) WITHOUT the code: it stays behind'; "      lock: $(Get-Content "$D\locked.txt" -ErrorAction SilentlyContinue)"; "      runs: $(@(Get-Process charmap -ErrorAction SilentlyContinue).Count)"; NoCharmap
Case "classic-g$r" '^g' 'charmap' $false 'ordinary program WITH the code: it comes in front'; NoCharmap
Case "none$r" '^g' 'notepad' $false 'newer Notepad, none open: it comes in front'
Case "open$r" '^g' 'notepad' $false 'newer Notepad, already open behind the app: the new file comes in front'
if(Wins){ [void][W]::ShowWindow((Main),6) }; Start-Sleep 1; Case "small$r" '^g' 'notepad' $false 'newer Notepad, open but minimized: it comes in front'
NoNotepad; Case "twice$r" '^g' 'notepad' $true 'newer Notepad, Ctrl+G twice, none open: it comes in front'
Case "self-open$r" '^n' 'notepad' $false 'newer Notepad WITHOUT the code, already open: it comes in front by itself'
NoNotepad; Case "self-none$r" '^n' 'notepad' $false 'newer Notepad WITHOUT the code, none open: it comes in front by itself'; NoNotepad }
NoNotepad; Stop-Process -Id $broker.Id,$hostp.Id -Force -ErrorAction SilentlyContinue
