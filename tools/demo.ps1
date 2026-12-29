param([switch]$PopupOnly, [int]$Hotkey = 0x13)
# One isolated development session. No system key injection or sound changes.
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force artifacts/screens | Out-Null
. "$PSScriptRoot\window.ps1"
if(Get-JackWindows | Where-Object Class -eq 'JACK.Preview'){throw 'A JACK demo is already running'}
$exe = (Resolve-Path 'target\debug\JACK.exe').Path
$env:JACK_METRICS = "$pwd\artifacts\demo-$([DateTime]::Now.Ticks).csv"
$app = Start-Process $exe -WindowStyle Hidden -ArgumentList '--demo --no-shortcut --dpi=96' -PassThru -RedirectStandardError 'artifacts\demo.log'
$hostWindow = $null
try {
    $deadline = [DateTime]::UtcNow.AddSeconds(12)
    do {
        Start-Sleep -Milliseconds 125
        if($app.HasExited){throw 'JACK exited during startup'}
        $windows = Get-JackWindows -ProcessId $app.Id
        $main = $windows | Where-Object { $_.Class -eq 'Zed::Window' -and $_.Visible }
        $hostWindow = $windows | Where-Object Class -eq 'JACK.Preview'
    } until (($main -and $hostWindow) -or [DateTime]::UtcNow -gt $deadline)
    if(!$main -or !$hostWindow){throw 'Missing demo window'}
    Start-Sleep -Milliseconds 600
    if($app.ProcessName -cne 'JACK' -or $main.Title -cne 'JACK'){throw 'Incorrect product identity'}
    if(([JWin]::GetWindowLong($main.H,-16) -band 0xc10000) -ne 0){throw 'System caption or maximize enabled'}
    $rect=[JWin+Rect]::new()
    [void][JWin]::GetClientRect($main.H,[ref]$rect)
    "JACK development demo, client $($rect.r) x $($rect.b), no maximize"
    if($rect.r -ne 375 -or $rect.b -ne 500){throw 'Unexpected main window size'}
    Test-JackCaption $main 123 25 2
    Test-JackCaption $main 350 27 1
    $corners=0
    if([JWin]::DwmGetWindowAttribute($main.H,33,[ref]$corners,4) -ne 0 -or $corners -ne 2){throw "DWM corners $corners"}
    function Read-PopupBounds($window,[int]$desiredWidth,[int]$desiredHeight){
        $bounds=[JWin+Rect]::new()
        $nativePanel=$desiredWidth -eq 320
        if($nativePanel){
            $preference=0
            $border=0
            $mainBorder=0
            # DWMWA_VISIBLE_FRAME_BORDER_THICKNESS is readable. DWMWA_BORDER_COLOR is write-only.
            if([JWin]::DwmGetWindowAttribute($main.H,37,[ref]$mainBorder,4) -ne 0 -or $mainBorder -le 0){throw 'Main border query failed'}
            if([JWin]::DwmGetWindowAttribute($window.H,33,[ref]$preference,4) -ne 0 -or $preference -ne 2 -or
               [JWin]::DwmGetWindowAttribute($window.H,37,[ref]$border,4) -ne 0 -or $border -ne $mainBorder){
                throw "Unexpected DWM corners $preference or border $border"
            }
            Write-Host "DWM preference $preference, main and panel border ${border}px"
            if([JWin]::GetWindowRgnBox($window.H,[ref]$bounds) -ne 0){ throw 'Custom region overrides DWM' }
            if(![JWin]::GetClientRect($window.H,[ref]$bounds)){throw 'Missing native panel'}
        }elseif([JWin]::GetWindowRgnBox($window.H,[ref]$bounds) -lt 2){throw "Missing popup region. Visible $([JWin]::IsWindowVisible($window.H)), exited $($app.HasExited), foreground $([JWin]::Read([JWin]::GetForegroundWindow(),$true))"}
        $scale=$window.DPI/96
        $width=($bounds.r-$bounds.x)/$scale
        $height=($bounds.b-$bounds.y)/$scale
        Write-Host "JACK popup $width x $height logical pixels at $($window.DPI) DPI (host $($window.W) x $($window.B))"
        if([math]::Abs($width-$desiredWidth) -gt 2 -or [math]::Abs($height-$desiredHeight) -gt 2){throw "Unexpected popup geometry, expected $desiredWidth x $desiredHeight"}
        if($nativePanel){return $bounds}
        $region=[JWin]::CreateRectRgn(0,0,0,0)
        try{
            if([JWin]::GetWindowRgn($window.H,$region) -eq 0 -or [JWin]::PtInRegion($region,$bounds.x,$bounds.y)){throw 'Unclipped corner'}
        }finally{[void][JWin]::DeleteObject($region)}
        return $bounds
    }
    function Test-JackScroll([int]$x,[int]$y) {
        $point=0L
        [void][JWin]::ClientToScreen($main.H,[ref]$point)
        $location=([int]($point -band 0xffff)+$x)+(([int](($point -shr 32) -band 0xffff)+$y) -shl 16)
        [void][JWin]::PostMessage($main.H,0x200,0,$x+($y -shl 16))
        foreach($delta in -120,120){
            [void][JWin]::PostMessage($main.H,0x20A,($delta -shl 16),$location)
            Start-Sleep -Milliseconds 180
        }
        if($app.HasExited){throw 'Demo exited during scroll'}
    }
    function Test-JackDeviceHover($window,[double]$scale,[int]$selected,[int]$other,[string]$name) {
        # Sample clear of the label, check mark and microphone volume fill.
        $col=if($name -like 'main-*'){300}else{267}
        $x=[int]($col*$scale)
        [void][JWin]::PostMessage($window.H,0x200,0,[int](104*$scale)+([int]($other*$scale) -shl 16))
        Start-Sleep -Milliseconds 335
        Save-JackWindow $window "screens/$name-hover"
        $image=[Drawing.Bitmap]::new("$pwd\artifacts\screens\$name-hover.png")
        try {
            $base=$image.GetPixel(1,[int]($other*$scale)).R
            $first=$image.GetPixel($x,[int]($selected*$scale)).R
            $second=$image.GetPixel($x,[int]($other*$scale)).R
            if($name -like '*output'){
                if([Math]::Abs($first-($base+(255-$base)*0.04)) -gt 1 -or
                   [Math]::Abs($second-($base+(255-$base)*0.02)) -gt 1){
                    throw "$name expected 4% selected and 2% hover, got $first/$second over $base"
                }
            } elseif($first -ne $base -or $second -le $base){
                throw "$name unexpected selection/hover colors $first/$second, background $base"
            }
        } finally { $image.Dispose() }
        # Only outputs show the row hover over the selected device.
        $expected=if($name -like '*output'){255-(255-$base)*0.96*0.98}else{$base}
        [void][JWin]::PostMessage($window.H,0x200,0,[int](104*$scale)+([int]($selected*$scale) -shl 16))
        Start-Sleep -Milliseconds 230
        Save-JackWindow $window "screens/$name-selected-hover"
        $image=[Drawing.Bitmap]::new("$pwd\artifacts\screens\$name-selected-hover.png")
        try {
            if([Math]::Abs($image.GetPixel($x,[int]($selected*$scale)).R-$expected) -gt 1 -or
               $image.GetPixel($x,[int]($other*$scale)).R -ne $base){
                throw "$name unexpected row colors after moving to the selected device"
            }
        } finally { $image.Dispose() }
    }
    function Test-JackPanelRows([string]$name) {
        $before=[Drawing.Bitmap]::new("$pwd\artifacts\screens\quick-collapsed.png")
        $after=[Drawing.Bitmap]::new("$pwd\artifacts\screens\$name.png")
        try {
            # Compare all three sliders, including text, glyphs and gaps.
            for($y=[int](153*$scale);$y -lt 300*$scale;$y+=2){
                for($x=5;$x -lt $before.Width-5;$x+=3){
                    if($before.GetPixel($x,$y).ToArgb() -ne $after.GetPixel($x,$y).ToArgb()){
                        throw "Mixer moved in $name at $x,$y"
                    }
                }
            }
        } finally { $before.Dispose(); $after.Dispose() }
    }
    function Test-JackVolume($window,[int]$x,[int]$y,[int]$end,[string]$name) {
        function Get-AdjustCount {
            @(Get-Content -LiteralPath $env:JACK_METRICS | Where-Object { $_ -match '^adjust,' }).Count
        }
        $before=Get-AdjustCount
        $from=$x+($y -shl 16)
        $to=$end+($y -shl 16)
        [void][JWin]::PostMessage($window.H,0x200,0,$from)
        [void][JWin]::PostMessage($window.H,0x201,1,$from)
        Start-Sleep -Milliseconds 320
        if((Get-AdjustCount) -le $before){ throw "$name icon did not start the drag" }
        $initial=Get-AdjustCount
        $middle=[int](($x+$end)/2)+($y -shl 16)
        [void][JWin]::PostMessage($window.H,0x200,1,$middle)
        Start-Sleep -Milliseconds 240
        if((Get-AdjustCount) -le $initial){ throw "$name did not follow the pointer" }
        Save-JackWindow $window "screens/$name-pressed"
        # Move beyond both captured ends without changing the hit rectangle.
        $client=[JWin+Rect]::new()
        [void][JWin]::GetClientRect($window.H,[ref]$client)
        foreach($side in 'left','right'){
            $over=if($side -eq 'left'){-125}else{$client.r+125}
            [void][JWin]::PostMessage($window.H,0x200,1,($over -band 65535)+($y -shl 16))
            Start-Sleep -Milliseconds 325
            Save-JackWindow $window "screens/$name-$side"
            $image=[Drawing.Bitmap]::new("$pwd\artifacts\screens\$name-$side.png")
            try {
                $panelVolume=$name.StartsWith('quick-')
                $inset=if($panelVolume){8*$window.DPI/96}else{16}
                $edge=if($side -eq 'left'){0}else{$image.Width-1}
                $sign=if($side -eq 'left'){1}else{-1}
                $base=$image.GetPixel($edge,$y).ToArgb()
                $reach=@(1..([int]$inset) | Where-Object {
                    $pixel=$image.GetPixel(($edge+$sign*$_),$y)
                    # At 100% measure blue paint, excluding the page scrollbar.
                    if($side -eq 'right'){ $pixel.B -gt $pixel.R+120 }else{ $pixel.ToArgb() -ne $base }
                })
                if(!$reach.Count -or $reach[0] -lt 2 -or $reach[0] -gt $inset-4){
                    throw "$name $side stretch missing or clipped at $($reach[0])"
                }
                Write-Host "$name $side overrun has $($reach[0]) px of free space"
            } finally { $image.Dispose() }
        }
        $moving=Get-AdjustCount
        [void][JWin]::PostMessage($window.H,0x202,0,$to)
        Start-Sleep -Milliseconds 250
        if((Get-AdjustCount) -le $moving){ throw "$name did not apply the release position" }
        $released=Get-AdjustCount
        [void][JWin]::PostMessage($window.H,0x200,0,$from)
        $point=0L
        [void][JWin]::ClientToScreen($window.H,[ref]$point)
        $location=([int]($point -band 0xffff)+$x)+(([int](($point -shr 32) -band 0xffff)+$y) -shl 16)
        foreach($delta in -120,120){
            [void][JWin]::PostMessage($window.H,0x20A,($delta -shl 16),$location)
            Start-Sleep -Milliseconds 400
            if((Get-AdjustCount) -ne $released){ throw "$name wheel changed the volume" }
            if($name -eq 'output' -and $delta -lt 0){Save-JackWindow $window 'screens/volume-scroll'}
        }
        "$name passed icon drag, release and wheel isolation"
    }
    function Test-JackIndicator([string]$name,[int]$left) {
        $image=[Drawing.Bitmap]::new("$pwd\artifacts\screens\$name.png")
        try {
            # The faint separator continues past both ends of the inset tabs.
            # Measure contrast locally because the scrollbar blurs into the header.
            foreach($x in 0..374){
                if($x -ge $left -and $x -lt ($left+109)){continue}
                $contrast=$image.GetPixel($x,91).R-$image.GetPixel($x,90).R
                if($contrast -lt 7 -or $contrast -gt 11){
                    throw "Header separator missing at x=$x in $name"
                }
            }
            $lit=@(0..374 | Where-Object { $image.GetPixel($_,91).R -gt 220 })
            if($lit.Count -ne 109 -or $lit[0] -ne $left -or $lit[-1] -ne $left+108){
                throw "Unexpected tab indicator in $name"
            }
        } finally { $image.Dispose() }
    }
    if(!$PopupOnly){
    Save-JackWindow $main 'screens/current-output'
    Test-JackIndicator 'current-output' 12
    # Measure both 40px hover surfaces and the clear gap between them.
    $edges=foreach($y in 360,408){
        [void][JWin]::PostMessage($main.H,0x200,0,140+($y -shl 16))
        Start-Sleep -Milliseconds 300
        Save-JackWindow $main "screens/app-row-$y"
        $image=[Drawing.Bitmap]::new("$pwd\artifacts\screens\app-row-$y.png")
        try {
            $base=$image.GetPixel(265,330).R
            $ys=@(330..430 | Where-Object { $image.GetPixel(265,$_).R -gt $base })
            if($ys.Count -ne 40){throw "Expected 40px app hover, got $($ys.Count)"}
            $ys[0]
        } finally { $image.Dispose() }
    }
    $gap=$edges[1]-$edges[0]-40
    if($gap -ne 8){throw "Unexpected app row gap $gap"}
    Write-Host "App row gap $gap px"
    # Only the long second label reaches x=150..180. Check the handoff
    # from the floating row to the list and again after a second tween would end.
    function Test-JackReorder([int]$startY,[int]$endY,[int]$longY){
        $from=140+($startY -shl 16)
        $to=140+($endY -shl 16)
        [void][JWin]::PostMessage($main.H,0x200,0,$from)
        Start-Sleep -Milliseconds 90
        [void][JWin]::PostMessage($main.H,0x201,1,$from)
        Start-Sleep -Milliseconds 90
        [void][JWin]::PostMessage($main.H,0x200,1,$to)
        Start-Sleep -Milliseconds 180
        [void][JWin]::PostMessage($main.H,0x202,0,$to)
        foreach($delay in 390,420){
            Start-Sleep -Milliseconds $delay
            $name="reorder-$startY-$delay"
            Save-JackWindow $main "screens/$name"
            $image=[Drawing.Bitmap]::new("$pwd\artifacts\screens\$name.png")
            try {
                foreach($y in 360,408){
                    $bright=0
                    for($i=$y-9;$i -le $y+9;$i++){
                        for($x=150;$x -le 180;$x++){
                            if($image.GetPixel($x,$i).R -gt 150){$bright++}
                        }
                    }
                    if(($bright -gt 12) -ne ($y -eq $longY)){throw "Unexpected app position in $name at $y"}
                }
            } finally { $image.Dispose() }
        }
    }
    Test-JackReorder 408 354 360
    Test-JackReorder 360 414 408
    # Drag to both limits and measure the free space below the header and above the bottom.
    function Test-JackThumb([string]$name,[bool]$bottom){
        $image=[Drawing.Bitmap]::new("$pwd\artifacts\screens\$name.png")
        try {
            $thumb=@(92..499 | Where-Object { $image.GetPixel(370,$_).R -gt 45 })
            if(!$thumb.Count){throw "Missing scrollbar in $name"}
            $gap=if($bottom){499-$thumb[-1]}else{$thumb[0]-92}
            $expected=if($bottom){5}else{1}
            if($gap -ne $expected){throw "Unexpected scrollbar gap in $name ($gap px)"}
        } finally { $image.Dispose() }
    }
    function Move-JackThumb([int]$from,[int]$to){
        [void][JWin]::PostMessage($main.H,0x200,0,370+($from -shl 16))
        [void][JWin]::PostMessage($main.H,0x201,1,370+($from -shl 16))
        Start-Sleep -Milliseconds 90
        [void][JWin]::PostMessage($main.H,0x200,1,370+($to -shl 16))
        [void][JWin]::PostMessage($main.H,0x202,0,370+($to -shl 16))
        Start-Sleep -Milliseconds 450
    }
    Test-JackThumb 'current-output' $false
    Move-JackThumb 108 491
    Save-JackWindow $main 'screens/scroll-bottom'
    Test-JackThumb 'scroll-bottom' $true
    Move-JackThumb 483 96
    Save-JackWindow $main 'screens/scroll-top'
    Test-JackThumb 'scroll-top' $false
    Test-JackDeviceHover $main 1 160 208 'output'
    Test-JackVolume $main 36 304 310 'output'
    Send-JackClick $main 232 304
    Save-JackWindow $main 'screens/groups'
    # Switch output directly and return via keyboard.
    Send-JackClick $main 218 205
    Send-JackKey $main 0x24
    Send-JackKey $main 0x0d
    Test-JackScroll 205 203
    # Drag the first app into Chat. Use only the demo HWND.
    $from=140+(361 -shl 16)
    $to=140+(485 -shl 16)
    [void][JWin]::PostMessage($main.H,0x200,0,$from)
    Start-Sleep -Milliseconds 90
    [void][JWin]::PostMessage($main.H,0x201,1,$from)
    Start-Sleep -Milliseconds 90
    [void][JWin]::PostMessage($main.H,0x200,1,$to)
    Start-Sleep -Milliseconds 75
    [void][JWin]::PostMessage($main.H,0x202,0,$to)
    Start-Sleep -Milliseconds 500
    function Save-JackTransition([int]$x,[int]$y,[int]$ms,[string]$name) {
        $point=$x+($y -shl 16)
        [void][JWin]::PostMessage($main.H,0x200,0,$point)
        Start-Sleep -Milliseconds 60
        [void][JWin]::PostMessage($main.H,0x201,1,$point)
        Start-Sleep -Milliseconds 55
        [void][JWin]::PostMessage($main.H,0x202,0,$point)
        Start-Sleep -Milliseconds $ms
        Save-JackWindow $main "screens/$name"
        if($name -match '^(theme|language)-'){
            Start-Sleep -Milliseconds 55
            Save-JackWindow $main "screens/$name-late"
        }
        Start-Sleep -Milliseconds 380
    }
    Save-JackTransition 310 72 70 'tab-transition'
    Save-JackWindow $main 'screens/current-settings'
    Send-JackClick $main 330 162
    Save-JackWindow $main 'screens/login-on'
    Send-JackClick $main 330 162
    Test-JackScroll 150 186
    Save-JackTransition 325 235 65 'shortcut-opening'
    Save-JackWindow $main 'screens/shortcut-open'
    Save-JackTransition 325 235 125 'shortcut-closing'
    Save-JackWindow $main 'screens/shortcut-closed'
    $colors=foreach($state in 'closed','opening','open','closing'){
        $image=[Drawing.Bitmap]::new("$pwd\artifacts\screens\shortcut-$state.png")
        try {
            # Brightest pixel of the shortcut label, between the switch and next heading.
            (274..305 | ForEach-Object { $y=$_
                56..95 | ForEach-Object { $image.GetPixel($_,$y).R }
            } | Measure-Object -Maximum).Maximum
        } finally { $image.Dispose() }
    }
    if($colors[1] -le $colors[0] -or $colors[1] -ge $colors[2] -or
       $colors[3] -le $colors[0] -or $colors[3] -ge $colors[2]){
        throw "Shortcut label did not fade in both directions ($colors)"
    }
    Save-JackTransition 295 333 62 'language-opening'
    Send-JackClick $main 180 140
    Send-JackClick $main 180 140
    Save-JackWindow $main 'screens/current-language'
    foreach($y in 84,140){
        [void][JWin]::PostMessage($main.H,0x200,0,180+($y -shl 16))
        Start-Sleep -Milliseconds 220
        Save-JackWindow $main "screens/language-option-$y"
        $image=[Drawing.Bitmap]::new("$pwd\artifacts\screens\language-option-$y.png")
        try {
            $ys=@(56..167 | Where-Object { $image.GetPixel(230,$_).R -gt $image.GetPixel(230,55).R })
            if($ys.Count -ne 48 -or $ys[0] -ne $y-24){throw "Unexpected language row at $y"}
        } finally { $image.Dispose() }
    }
    Send-JackClick $main 180 84
    Test-JackCaption $main 25 26 1
    Save-JackTransition 25 26 65 'language-closing'
    Save-JackTransition 295 388 60 'theme-opening'
    Send-JackClick $main 180 140
    Send-JackClick $main 180 140
    Save-JackWindow $main 'screens/current-theme'
    Send-JackClick $main 180 198
    Save-JackTransition 25 26 65 'theme-closing'
    $reference=[Drawing.Bitmap]::new("$pwd\artifacts\screens\current-settings.png")
    try {
    foreach($frame in 'tab-transition','language-opening','language-closing','theme-opening','theme-closing','language-opening-late','language-closing-late','theme-opening-late','theme-closing-late'){
        $image=[Drawing.Bitmap]::new("$pwd\artifacts\screens\$frame.png")
        try {
            # Window controls stay identical in both directions, including the icons.
            foreach($y in 12..39){foreach($x in 295..362){
                if($image.GetPixel($x,$y).ToArgb() -ne $reference.GetPixel($x,$y).ToArgb()){
                    throw "Window controls changed at $x,$y in $frame"
                }
            }}
            # Check the entire indicator width, excluding text and short glyphs.
            foreach($y in 52..96){
                $run=0
                foreach($x in 0..374){
                    if($image.GetPixel($x,$y).R -gt 65){$run++}else{$run=0}
                    if($run -ge 100){
                        if($y -ne 91){throw "Tab underline moved to y=$y in $frame"}
                        Write-Host "$frame underline at y=$y"
                        break
                    }
                }
            }
        } finally { $image.Dispose() }
    }
    } finally { $reference.Dispose() }
    Send-JackClick $main 185 70
    Test-JackVolume $main 36 158 290 'input'
    Send-JackClick $main 140 206
    Save-JackWindow $main 'screens/current-input'
    Test-JackIndicator 'current-input' 133
    Test-JackDeviceHover $main 1 206 158 'main-mic'
    # Second microphone, x=16..358, y=186..225. No line between rows.
    $image=[Drawing.Bitmap]::new("$pwd\artifacts\screens\current-input.png")
    try {
        $base=$image.GetPixel(0,206).R
        $edges=@(0..374 | Where-Object { $image.GetPixel($_,206).R -ne $base })
        $rows=@(130..235 | Where-Object { $image.GetPixel(24,$_).R -ne $base })
        if($edges[0] -ne 16 -or $edges[-1] -ne 358 -or $rows[0] -ne 186 -or $rows[-1] -ne 225){
            throw 'Unexpected microphone bounds'
        }
        foreach($y in 178..185){
            if($image.GetPixel(120,$y).R -ne $base){throw 'Unexpected microphone divider'}
        }
    } finally { $image.Dispose() }
    Test-JackIndicator 'current-settings' 254
    }
    # Registration and delivery are separate. WM_HOTKEY targets this preview.
    foreach($vk in $Hotkey,0x91,0) {
        if([JWin]::SendMessage($hostWindow.H,0x8016,0,$vk) -ne 1){
            throw "Could not bind VK $vk. Check for another process using this key."
        }
        if($vk -eq $Hotkey){
            [void][JWin]::PostMessage($hostWindow.H,0x8015,1,0x202)
            Start-Sleep -Milliseconds 780
            $panel = Get-JackWindows -ProcessId $app.Id | Where-Object { $_.Class -eq 'Zed::Window' -and $_.Visible -and $_.H -ne $main.H }
            if(!$panel){throw 'Quick controls did not open'}
            # Two demo outputs, three groups, and two inputs in the same panel.
            $panelBounds=Read-PopupBounds $panel 320 358
            $scale=$panel.DPI/96
            Test-JackVolume $panel ($panelBounds.x+32*$scale) ($panelBounds.y+180*$scale) ($panelBounds.x+249*$scale) 'quick-group'
            Send-JackClick $panel ($panelBounds.x+180*$scale) ($panelBounds.y+113*$scale)
            $panelBounds=Read-PopupBounds $panel 320 358
            Save-JackWindow $panel 'screens/quick-collapsed'
            # The output heading is informational and does not toggle the list.
            Send-JackClick $panel (100*$scale) (25*$scale)
            $null=Read-PopupBounds $panel 320 358
            Test-JackDeviceHover $panel $scale 112 64 'quick-output'
            $point=0L
            [void][JWin]::ClientToScreen($panel.H,[ref]$point)
            $location=([int]($point -band 0xffff)+[int](140*$scale))+(([int](($point -shr 32) -band 0xffff)+[int](194*$scale)) -shl 16)
            [void][JWin]::PostMessage($panel.H,0x20A,(-120 -shl 16),$location)
            Start-Sleep -Milliseconds 270
            Save-JackWindow $panel 'screens/quick-wheel'
            Test-JackPanelRows 'quick-wheel'
            $toggle=[int](100*$scale)+([int](335*$scale) -shl 16)
            [void][JWin]::PostMessage($panel.H,0x200,0,$toggle)
            [void][JWin]::PostMessage($panel.H,0x201,1,$toggle)
            Start-Sleep -Milliseconds 65
            [void][JWin]::PostMessage($panel.H,0x202,0,$toggle)
            Start-Sleep -Milliseconds 110
            Save-JackWindow $panel 'screens/quick-expanding'
            Test-JackPanelRows 'quick-expanding'
            Start-Sleep -Milliseconds 320
            $expanded=Read-PopupBounds $panel 320 450
            Save-JackWindow $panel 'screens/quick-expanded'
            Test-JackPanelRows 'quick-expanded'
            $micY = if($PopupOnly){374}else{422}
            $otherY = if($PopupOnly){422}else{374}
            Test-JackDeviceHover $panel $scale $micY $otherY 'quick-input'
            Test-JackVolume $panel ($expanded.x+32*$scale) ($expanded.y+$micY*$scale) ($expanded.x+245*$scale) 'quick-mic'
            Save-JackWindow $panel 'screens/current-quick'
            Send-JackClick $panel (100*$scale) (335*$scale)
            $null=Read-PopupBounds $panel 320 358
            Save-JackWindow $panel 'screens/quick-reclosed'
            Test-JackPanelRows 'quick-reclosed'
            Send-JackKey $panel 0x1b
            if([JWin]::IsWindowVisible($panel.H)){throw 'Escape did not close quick controls'}
            [void][JWin]::PostMessage($hostWindow.H,0x8015,1,0x205)
            Start-Sleep -Milliseconds 500
            $menu=Get-JackWindows -ProcessId $app.Id | Where-Object { $_.Class -eq 'Zed::Window' -and $_.Visible -and $_.H -ne $main.H }
            $bounds=Read-PopupBounds $menu 160 72
            Send-JackKey $menu 0x1b
            [void][JWin]::PostMessage($hostWindow.H,0x312,1,($Hotkey -shl 16))
            Start-Sleep -Milliseconds 500
            $hot=Get-JackWindows -ProcessId $app.Id | Where-Object { $_.Class -eq 'Zed::Window' -and $_.Visible -and $_.H -ne $main.H }
            if(!$hot){throw 'WM_HOTKEY did not open the preview'}
            [void][JWin]::PostMessage($hostWindow.H,0x312,1,($Hotkey -shl 16))
            Start-Sleep -Milliseconds 420
            if([JWin]::IsWindowVisible($hot.H)){throw 'Same shortcut did not close the panel'}
            [void][JWin]::PostMessage($hostWindow.H,0x8015,1,0x203)
            [void][JWin]::PostMessage($hostWindow.H,0x8015,1,0x202)
            Start-Sleep -Milliseconds 420
            $visible=@(Get-JackWindows -ProcessId $app.Id | Where-Object { $_.Class -eq 'Zed::Window' -and $_.Visible })
            if($visible.Count -ne 1 -or $visible[0].H -ne $main.H){throw 'Tray double-click failed'}
        }
    }
    $events = Get-Content -LiteralPath $env:JACK_METRICS
    $events | Where-Object {$_ -notmatch '^audio,'}
    foreach($kind in 'mic-release','group-release','output'){
        $completed=@($events -match "^audio,\d+,$kind,done,")
        if(!$completed.Count){throw "Missing $kind measurement"}
        foreach($row in $completed){
            $request=($row -split ',')[1]
            foreach($stage in 'start','write','readback','ui'){
                if(!($events -match "^audio,$request,$kind,$stage,")){throw "Missing $stage for request $request"}
            }
        }
    }
    if($events -match '^audio,\d+,[^,]+,failed,'){throw 'Audio request failed'}
    if(!$PopupOnly -and @($events -match '^move,').Count -lt 3){throw 'Missing app placement'}
    if(!$PopupOnly -and (@($events -match '^startup-on,').Count -ne 1 -or @($events -match '^startup-off,').Count -ne 1)){ throw 'Startup did not toggle both ways' }
    $expectedSwitches=if($PopupOnly){1}else{4}
    if(@($events -match '^switch,').Count -ne $expectedSwitches){throw 'Unexpected demo device selections'}
    if($app.HasExited){throw 'Unexpected exit'}
    "Demo passed. VK $hotkey and Scroll Lock registration and release, tray callbacks, native panel frame, rounded tray menu, device and tab selection."
} finally {
    if(!$app.HasExited -and $hostWindow) {
        [void][JWin]::PostMessage($hostWindow.H,0x10,0,0)
        if(!$app.WaitForExit(5000)){throw 'JACK demo did not exit'}
    }
}
