# How does the newer Notepad behave when a file is opened while it already runs? Only looks at its own files
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class W { public delegate bool P(IntPtr h, IntPtr l);
[DllImport("user32.dll")] public static extern bool EnumWindows(P p, IntPtr l);
[DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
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
# the same call and the same wait as #3635, with a mark when it is over and what the agent would then read
function Agent($n){ $f="$D\$n.md"; Set-Content $f "text $n"; $c="`$s=(Get-Date).AddMilliseconds(-50); & notepad.exe '$f'; Get-CimInstance Win32_Process -Filter ""ParentProcessId=`$PID"" | Where-Object { `$_.CreationDate -ge `$s -and `$_.Name -ne 'conhost.exe' } | ForEach-Object { Wait-Process -Id `$_.ProcessId -ErrorAction SilentlyContinue }; Set-Content '$D\$n.done' (Get-Content -Raw '$f')"
  Start-Process powershell.exe -WindowStyle Hidden -ArgumentList '-NoProfile','-EncodedCommand',([Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($c))); Start-Sleep 5; Say "agent call for $n"; State }
function State { Get-ChildItem "$D\*.md" -Exclude warm.md | ForEach-Object { $d=[IO.Path]::ChangeExtension($_.FullName,'.done'); "      $($_.BaseName): file [$((Get-Content -Raw $_.FullName).Trim())], agent " + $(if(Test-Path $d){ "GOT [$((Get-Content -Raw $d).Trim())]" } else { 'waits' }) } }
function Open($f){ $s=$clock.Elapsed.TotalSeconds; $p=Start-Process notepad.exe -ArgumentList "`"$f`"" -PassThru; $null=$p.Handle; if($p.WaitForExit(6000)){ Say "start of $(Split-Path -Leaf $f) ENDED after $([math]::Round($clock.Elapsed.TotalSeconds-$s,2)) s, code $($p.ExitCode)" } else { Say "start of $(Split-Path -Leaf $f) still runs after 6 s, pid $($p.Id)" } }
# a fresh sign-in: wait for the newer Notepad to be set up, and close the first-run page that covers the screen
for($i=0;$i -lt 120 -and -not (Test-Path "$env:LOCALAPPDATA\Microsoft\WindowsApps\notepad.exe");$i++){ Start-Sleep 1 }
Say "notepad alias there: $(Test-Path "$env:LOCALAPPDATA\Microsoft\WindowsApps\notepad.exe")"
Get-Process WWAHost,UserOOBEBroker,CloudExperienceHost* -ErrorAction SilentlyContinue | ForEach-Object { "      closing $($_.ProcessName)"; Stop-Process -Id $_.Id -Force }; Start-Sleep 3
Set-Content "$D\warm.md" 'warm'; for($i=0;$i -lt 8;$i++){ $p=Start-Process notepad.exe -ArgumentList "$D\warm.md" -PassThru; Start-Sleep 4; $new=@(Get-Process notepad -ErrorAction SilentlyContinue | Where-Object Path -like '*WindowsApps*'); if($new){ break }; Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force }
Show "newer Notepad up after $i tries"; Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 2
Start-Process explorer.exe "shell:AppsFolder\Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"; Start-Sleep 4; Show 'a person has Notepad open already'; Click
Agent 'one'; Show 'one is open'; Click; Keys '^{HOME}oat '; Say "in front: $([W]::All() | Where-Object { $_.Split('|')[0] -eq [string][W]::GetForegroundWindow() })"; Show 'typed in one, not saved'; State
Keys '^s'; Start-Sleep 1; Say 'saved one'; State; Show 'one saved, still open'
Agent 'two'; Click; Keys '^{HOME}corn '; Keys '^s'; Say 'two typed and saved'; State
Keys '^w'; Start-Sleep 2; Show 'closed the tab of two'; State
Agent 'three'; Click; Keys '^{HOME}bean '; Keys '^w'; Start-Sleep 1; Show 'three typed, tab closed without saving'; State; Keys '{ESC}'; Start-Sleep 1; Say 'escape'; State
[void][W]::PostMessage((Main),0x10,[IntPtr]::Zero,[IntPtr]::Zero); Start-Sleep 4; Show 'window closed while three is not saved'; State
Agent 'four'; Show 'Notepad was closed, four opened'; State
