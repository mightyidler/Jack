# Check the actual RT_GROUP_ICON entries without running the app or the installer.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class JackIconResources {
    delegate bool NameCallback(IntPtr module, IntPtr type, IntPtr name, IntPtr data);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode)]
    static extern IntPtr LoadLibraryEx(string path, IntPtr file, uint flags);
    [DllImport("kernel32.dll")]
    static extern bool FreeLibrary(IntPtr module);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode)]
    static extern bool EnumResourceNames(IntPtr module, IntPtr type, NameCallback cb, IntPtr data);
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode)]
    static extern IntPtr FindResource(IntPtr module, IntPtr id, IntPtr type);
    [DllImport("kernel32.dll")]
    static extern uint SizeofResource(IntPtr module, IntPtr resource);
    [DllImport("kernel32.dll")]
    static extern IntPtr LoadResource(IntPtr module, IntPtr resource);
    [DllImport("kernel32.dll")]
    static extern IntPtr LockResource(IntPtr resource);

    static byte[] Read(IntPtr module, IntPtr name, int type) {
        var resource = FindResource(module, name, (IntPtr)type);
        if (resource == IntPtr.Zero) throw new Exception("Missing resource");
        var data = new byte[SizeofResource(module, resource)];
        Marshal.Copy(LockResource(LoadResource(module,resource)), data, 0, data.Length);
        return data;
    }
    public static void Verify(string path, byte[] ico, byte[] logo, bool application) {
        // LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE
        var module = LoadLibraryEx(path, IntPtr.Zero, 0x22);
        if (module == IntPtr.Zero) throw new Exception("Cannot inspect " + path);
        try {
            int count = BitConverter.ToUInt16(ico,4);
            byte[] group = null;
            EnumResourceNames(module, (IntPtr)14, (m,t,n,d) => {
                if (application && n != (IntPtr)1) return true;
                group = Read(m,n,14);
                return false;
            }, IntPtr.Zero);
            if (group == null || BitConverter.ToUInt16(group,4) != count)
                throw new Exception("Incorrect icon group in " + path);
            for (int i=0; i<count; i++) {
                int index = 6 + i*16;
                int pos = BitConverter.ToInt32(ico,index+12);
                int size = BitConverter.ToInt32(ico,index+8);
                bool found = false;
                for (int j=0; j<count; j++) {
                    int entry = 6 + j*14;
                    if (group[entry]!=ico[index] || group[entry+1]!=ico[index+1]) continue;
                    var data = Read(module,(IntPtr)BitConverter.ToUInt16(group,entry+12),3);
                    found = ico.AsSpan(pos,size).SequenceEqual(data);
                    if (found) break;
                }
                if (!found) throw new Exception("Frame mismatch at " + ico[index] + " in " + path);
            }
            if (application && System.IO.File.ReadAllBytes(path).AsSpan().IndexOf(logo)<0)
                throw new Exception("Header PNG missing in " + path);
        } finally { FreeLibrary(module); }
    }
}
'@
$root = Split-Path $PSScriptRoot
$ico = [IO.File]::ReadAllBytes("$root\assets\icon.ico")
$logo = [IO.File]::ReadAllBytes("$root\assets\logo.png")
$sizes = for($i=0; $i -lt [BitConverter]::ToUInt16($ico,4); $i++){
    $entry = 6 + 16*$i
    $side = if($ico[$entry]){[int]$ico[$entry]}else{256}
    $offset = [BitConverter]::ToInt32($ico,$entry+12)
    $length = [BitConverter]::ToInt32($ico,$entry+8)
    if ($side -eq 256 -and ($length -ne $logo.Length -or
        -not [Linq.Enumerable]::SequenceEqual([byte[]]$ico[$offset..($offset+$length-1)], $logo))) {
        throw 'Header PNG differs from the 256 px Windows icon'
    }
    $stream = [IO.MemoryStream]::new($ico,$offset,$length,$false)
    $bitmap = [Drawing.Bitmap]::new($stream)
    try {
        if ($bitmap.Width -ne $side -or $bitmap.Height -ne $side -or
            $bitmap.GetPixel(0,0).A -gt 5 -or $bitmap.GetPixel($side/2,$side/2).A -lt 250) {
            throw "Invalid dimensions or transparency at $side px"
        }
        $side
    } finally {
        $bitmap.Dispose()
        $stream.Dispose()
    }
}
if (($sizes -join ',') -ne '16,20,24,28,32,36,40,44,48,56,60,64,72,80,96,128,256') {throw 'Wrong icon sizes'}
foreach($file in 'target\debug\JACK.exe','target\release\JACK.exe','artifacts\JACK-1.0.0-x64-Setup.exe') {
    [JackIconResources]::Verify("$root\$file",$ico,$logo,$file.EndsWith('\JACK.exe'))
    "$file matches all $($sizes.Count) icon frames."
}
