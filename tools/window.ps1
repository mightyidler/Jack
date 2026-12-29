Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class JWin {
[DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h,int id,out int value,int bytes);
[DllImport("user32.dll")] public static extern int GetWindowRgnBox(IntPtr h,out Rect r);
[DllImport("user32.dll")] public static extern int GetWindowRgn(IntPtr h,IntPtr region);
[DllImport("gdi32.dll")] public static extern IntPtr CreateRectRgn(int x,int y,int r,int b);
[DllImport("gdi32.dll")] public static extern bool PtInRegion(IntPtr region,int x,int y);
[DllImport("gdi32.dll")] public static extern bool DeleteObject(IntPtr h);
[DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h,int m,int w,int l);
[DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref long pt);
[DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[DllImport("user32.dll")] public static extern int GetGuiResources(IntPtr h,int flag);
 [StructLayout(LayoutKind.Sequential)] public struct Rect { public int x,y,r,b; }
 public delegate bool WEnum(IntPtr h,IntPtr data);
 [DllImport("user32.dll")] public static extern bool EnumWindows(WEnum f,IntPtr data);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out int pid);
 [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h,out Rect r);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out Rect r);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr h,int n);
 [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc,uint f);
 [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h,int n);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,int m,int w,int l);
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h,IntPtr z,int x,int y,int w,int b,int flags);
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr c);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr h,StringBuilder s,int n);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h,StringBuilder s,int n);
 [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr h);
 public static string Read(IntPtr h,bool cls){var s=new StringBuilder(256); if(cls)GetClassName(h,s,256);else GetWindowText(h,s,256);return s.ToString();}
}
"@
[void][JWin]::SetThreadDpiAwarenessContext(-4)
function Get-JackWindows([int]$ProcessId = 0) {
 $procs=@(Get-Process JACK -ErrorAction SilentlyContinue|ForEach-Object Id)
 $wins=[Collections.Generic.List[object]]::new()
 [void][JWin]::EnumWindows({param($h,$d)
 $owner=0;[void][JWin]::GetWindowThreadProcessId($h,[ref]$owner)
 if ($owner -in $procs -and (!$ProcessId -or $owner -eq $ProcessId)){
 $r=[JWin+Rect]::new()
 [void][JWin]::GetWindowRect($h,[ref]$r)
 $wins.Add([pscustomobject]@{H=$h;Title=[JWin]::Read($h,$false);Class=[JWin]::Read($h,$true);Visible=[JWin]::IsWindowVisible($h);X=$r.x;Y=$r.y;W=$r.r-$r.x;B=$r.b-$r.y;DPI=[JWin]::GetDpiForWindow($h);Style=[JWin]::GetWindowLong($h,-16).ToString("X");Ex=[JWin]::GetWindowLong($h,-20).ToString("X")})
 };return $true},0)
 $wins
}
function Save-JackWindow($w,$name){
 if(!$w){throw "JACK window missing"}
 $r=[JWin+Rect]::new()
 [void][JWin]::GetClientRect($w.H,[ref]$r)
 $im=[Drawing.Bitmap]::new($r.r,$r.b)
 $g=[Drawing.Graphics]::FromImage($im)
 $dc=$g.GetHdc();$ok=[JWin]::PrintWindow($w.H,$dc,3);$g.ReleaseHdc($dc)
 $g.Dispose()
 if(!$ok){throw "PrintWindow failed"}
 $im.Save("$pwd\artifacts\$name.png",[Drawing.Imaging.ImageFormat]::Png);$im.Dispose()
}
function Send-JackClick($win,[int]$x,[int]$y){
 $l=$x+($y -shl 16)
 [void][JWin]::PostMessage($win.H,0x200,0,$l); Start-Sleep -Milliseconds 50
 [void][JWin]::PostMessage($win.H,0x201,1,$l); Start-Sleep -Milliseconds 65
 [void][JWin]::PostMessage($win.H,0x202,0,$l); Start-Sleep -Milliseconds 460
}
function Send-JackKey($win,[int]$key){
 [void][JWin]::PostMessage($win.H,0x100,$key,1)
 [void][JWin]::PostMessage($win.H,0x101,$key,1)
 Start-Sleep -Milliseconds 380
}

function Test-JackCaption($win,[int]$x,[int]$y,[int]$expected,[switch]$click,[switch]$double){
 $origin=0L;[void][JWin]::ClientToScreen($win.H,[ref]$origin)
 $l=($x+($origin -band 0xffffffffL)) + ((($origin -shr 32)+$y) -shl 16)
 [void][JWin]::PostMessage($win.H,512,0,($x+($y -shl 16)));Start-Sleep -Milliseconds 120
 $hit=[JWin]::SendMessage($win.H,0x84,0,$l)
 if($hit -ne $expected){throw "Caption expected $expected got $hit"}
 if($click){[void][JWin]::PostMessage($win.H,0xa1,$expected,$l);[void][JWin]::PostMessage($win.H,0xa2,$expected,$l)}
 if($double){[void][JWin]::PostMessage($win.H,0xa3,2,$l)}
 Start-Sleep -Milliseconds 280
}
