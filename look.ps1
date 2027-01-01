
$env:GHOSTEX_HOME='C:\rye-home'; New-Item -ItemType Directory -Force C:\rye-home | Out-Null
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
$E='C:\harness\release\harness.exe'; $runs=@{}
# one `ghostex prompt-editor` in its own console, as an agent would start it
function Agent($n,$quick,$shell,$node){ $f="$D\$n.md"; Set-Content $f "text $n"; $env:QUICK=$quick; $env:SHELL_EXE=$shell; if(-not $shell){ Remove-Item Env:SHELL_EXE -ErrorAction SilentlyContinue }
  $p=if($node){ $x=@((Resolve-Path .\agent.js).Path,$E,$f); if($node -eq 'raw'){ $x+='raw' }; Start-Process (Get-Command node.exe).Source -ArgumentList $x -PassThru } else { Start-Process $E -ArgumentList 'prompt-editor',$f -PassThru }; $null=$p.Handle; $runs[$n]=$p; $env:QUICK=$null; $env:SHELL_EXE=$null; Start-Sleep 6; State "call for $n" }
function State($t){ Say $t; $runs.Keys | Sort-Object | ForEach-Object { "      $($_): file [$((Get-Content -Raw "$D\$_.md").Trim())], agent " + $(if($runs[$_].HasExited){ "GOES ON, code $($runs[$_].ExitCode)" } else { 'waits' }) }; Wins | Where-Object { $_.Split('|')[2] -eq 'Notepad' } | ForEach-Object { "      window: $_" } }
function Write-In($t){ Click; Keys "^{HOME}$t " }
function CloseWindow { [void][W]::PostMessage((Main),0x10,[IntPtr]::Zero,[IntPtr]::Zero); Start-Sleep 4 }
function ToConsole($k){ $w=[W]::All() | Where-Object { $_ -like '*harness.exe*' -or $_ -like '*VIM*' -or $_ -like '*node.exe*' } | Select-Object -First 1; "      console: $w"; if($w){ [W]::keybd_event(0x12,0,0,[IntPtr]::Zero); [W]::keybd_event(0x12,0,2,[IntPtr]::Zero); [void][W]::SetForegroundWindow([IntPtr][long]$w.Split('|')[0]); Start-Sleep -Milliseconds 500; $script:n++; $b=New-Object Drawing.Bitmap 1024,768; $g=[Drawing.Graphics]::FromImage($b); $g.CopyFromScreen(0,0,0,0,$b.Size); $b.Save("$D\$script:n.png"); Keys $k; Start-Sleep 4 } }
function Open($f){ $s=$clock.Elapsed.TotalSeconds; $p=Start-Process notepad.exe -ArgumentList "`"$f`"" -PassThru; $null=$p.Handle; if($p.WaitForExit(6000)){ Say "start of $(Split-Path -Leaf $f) ENDED after $([math]::Round($clock.Elapsed.TotalSeconds-$s,2)) s, code $($p.ExitCode)" } else { Say "start of $(Split-Path -Leaf $f) still runs after 6 s, pid $($p.Id)" } }
# the older Notepad, and the same key handler as the try in winvm: does the call return after Notepad is closed, and when?
Say "$((Get-CimInstance Win32_OperatingSystem).Caption), session $((Get-Process -Id $PID).SessionId), PowerShell $($PSVersionTable.PSVersion)"
Get-Process WWAHost,UserOOBEBroker,CloudExperienceHost* -ErrorAction SilentlyContinue | Stop-Process -Force
function Shot($t){ $b=New-Object Drawing.Bitmap 1024,768; $g=[Drawing.Graphics]::FromImage($b); try { $g.CopyFromScreen(0,0,0,0,$b.Size); $b.Save("$D\$t.png") } catch { "      no picture: $_" }; "      in front: $([W]::All() | Where-Object { $_.Split('|')[0] -eq [string][W]::GetForegroundWindow() })" }
function Front($h){ [W]::keybd_event(0x12,0,0,[IntPtr]::Zero); [W]::keybd_event(0x12,0,2,[IntPtr]::Zero); [void][W]::SetForegroundWindow([IntPtr][long]$h); Start-Sleep -Milliseconds 700 }
function Tree($id,$in='        '){ Get-CimInstance Win32_Process -Filter "ParentProcessId=$id" | Where-Object Name -ne 'conhost.exe' | ForEach-Object { "$in$($_.ProcessId) $($_.Name) since $($_.CreationDate.ToString('HH:mm:ss.fff'))"; Tree $_.ProcessId "$in  " } }
function Try-Key($n,$way){ $f="$env:GHOSTEX_HOME\rye-$n.md"
  Set-Content "$D\$n-profile.ps1" @"
`$env:VISUAL='"C:\harness\release\harness.exe" prompt-editor'
Set-PSReadLineKeyHandler -Chord Ctrl+g -ScriptBlock { `$l=`$null;`$c=0;[Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]`$l,[ref]`$c); `$f=Join-Path $env:GHOSTEX_HOME rye-$n.md; Set-Content `$f `$l; Start-Sleep 0; cmd /c (`$env:VISUAL + [char]32 + `$f); Copy-Item `$f (`$f + [char]46 + [char]98); Set-Content (`$f + [char]46 + [char]116) `$env:TEMP }
`$Host.UI.RawUI.WindowTitle='RYE $n'
"@
  $p=Start-Process conhost.exe -ArgumentList 'powershell.exe','-NoLogo','-NoExit','-ExecutionPolicy','Bypass','-File',"$D\$n-profile.ps1" -PassThru; Start-Sleep 5
  $w=[W]::All() | Where-Object { $_ -like "*RYE $n*" } | Select-Object -First 1; Say "$n ($way): console $w"; Front $w.Split('|')[0]; Keys 'echo rye bread'; Shot "$n-1"; Keys '^g'; Start-Sleep 5; Shot "$n-2"
  $shell=(Get-CimInstance Win32_Process -Filter "ParentProcessId=$($p.Id)" | Where-Object Name -eq 'powershell.exe').ProcessId; Tree $shell
  if(-not (Wins)){ "      NO NOTEPAD"; return }; $np=(Wins | Select-Object -First 1); "      $np"; Front $np.Split('|')[0]; Click; Keys '^{HOME}oat '; Keys '^s'; "      file [$((Get-Content -Raw $f).Trim())], back $(Test-Path "$f.b")"; Shot "$n-3"
  if($n -eq 'w18-diag'){ Say 'check while Notepad is open'; powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\diag.ps1 | ForEach-Object { "        $_" } }
  Front $np.Split('|')[0]
  if($way -eq 'alt-f4'){ [Windows.Forms.SendKeys]::SendWait('%{F4}') } else { [void][W]::PostMessage([IntPtr][long]$np.Split('|')[0],0x10,[IntPtr]::Zero,[IntPtr]::Zero) }
  $c=[Diagnostics.Stopwatch]::StartNew(); while($c.Elapsed.TotalSeconds -lt 20 -and -not (Test-Path "$f.b")){ Start-Sleep -Milliseconds 200; if([int]$c.Elapsed.TotalSeconds -in 3,8,15){ "      after $([int]$c.Elapsed.TotalSeconds) s: Notepad open: $([bool](Wins))"; Tree $shell; Start-Sleep 1 } }
  if(Test-Path "$f.b"){ Say "$n ($way): agent GOT [$((Get-Content -Raw "$f.b").Trim())] $([math]::Round($c.Elapsed.TotalSeconds,1)) s after closing" } else { Say "$n ($way): NOTHING BACK after 20 s"; Tree $shell }; Shot "$n-4"; Stop-Process -Id $shell,$p.Id -Force -ErrorAction SilentlyContinue; Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force }
Try-Key 'w18-diag' 'alt-f4'; Say 'check after closing'; powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\diag.ps1 | ForEach-Object { "        $_" }
