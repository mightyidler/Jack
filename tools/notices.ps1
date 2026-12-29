# Run from the workspace root with PowerShell 7.
$ErrorActionPreference='Stop'
$json=cargo metadata --locked --format-version 1 --filter-platform x86_64-pc-windows-msvc
if ($LASTEXITCODE) {throw 'cargo metadata failed'}
$packages=($json|ConvertFrom-Json -AsHashtable).packages
$notices=[Collections.Generic.Dictionary[string,object]]::new([StringComparer]::Ordinal)
$index=[Text.StringBuilder]::new()
foreach($p in ($packages|Sort-Object name,version)){
 if(!$p.source -and $p.name -ne 'gpui_renderer_d3d11'){continue}
 $dir=Split-Path $p.manifest_path
 $texts=@(Get-ChildItem -LiteralPath $dir -File | Where-Object Name -Match '^(license|copying|licence|notice|copyright)' | Sort-Object Name | ForEach-Object {Get-Content -Raw -LiteralPath $_.FullName -Encoding utf8})
 if(!$texts.Count){
  $alias=switch -Regex ($p.name){
   '^accesskit' {'accesskit'}
   '^profiling' {'profiling'}
   '^lyon_' {'lyon_geom'}
   default {$p.name}
  }
  if ($alias -in 'seahash','safer-bytes'){
   $author=if($alias -eq 'seahash'){'ticki and Tom Almeida'}else{'Daniel Eades'}
   $texts=@((Get-Content -Raw licenses/svg_fmt.txt) -replace '2019 Nicolas Silva',$author)
  }else{
   $texts=@(Get-Content -Raw "licenses/$alias.txt")
  }
 }
 $id="$($p.name) $($p.version)"
 [void]$index.AppendLine("$id | $($p.license) | https://crates.io/crates/$($p.name)/$($p.version)")
 foreach($notice in $texts){
  $key=$notice.Replace("`r`n","`n").Trim() -replace '(?m)[ \t]+$',''
  if(!$notices.ContainsKey($key)){$notices[$key]=[Collections.Generic.List[string]]::new()}
  $notices[$key].Add($id)
 }
}
foreach($pair in $notices.GetEnumerator()){
 [void]$index.AppendLine().AppendLine('============================================================')
 [void]$index.AppendLine(($pair.Value -join ', ')).AppendLine().AppendLine($pair.Key)
}
[IO.File]::WriteAllText("$pwd\THIRD_PARTY_LICENSES.txt",$index.ToString().Replace("`r`n","`n"))
