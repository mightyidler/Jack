param([Parameter(Mandatory)][ValidateSet('Prepare','Sign','Verify','Publish')][string]$Action)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$tag = $env:GITHUB_REF_NAME
if ($env:GITHUB_REPOSITORY -ine 'mightyidler/Jack' -or $env:GITHUB_REF_TYPE -ne 'tag' -or
    $tag -cnotmatch '^v[0-9]+\.[0-9]+\.[0-9]+$') { throw 'Expected a JACK release tag' }
$version = $tag.Substring(1)
$file = "JACK-$version-x64-Setup.exe"
$setup = "artifacts/$file"
$signerDir = Join-Path $env:RUNNER_TEMP 'jack-signer/node_modules/@tauri-apps'
switch ($Action) {
    Prepare {
        if (!(Test-Path -LiteralPath $setup)) { throw "Missing $setup" }
        # Same CLI binaries and SHA512 checksums as the previous desktop lockfile.
        $hashes = @{
            'cli' = '7FBFCBB18EF84956F50A198E3F0D5A8CEA718A2D064B30C082658745C8BC25462EB9A8B4E2B5EC49B1686E9981D2C3F60DD96F303FC1E59A2D127F0638631152'
            'cli-win32-x64-msvc' = '2FBC277560205F698B5BB6A5B30A4BDDDD51D0FF453765980601DA424018101C471C6918E2F157F428DC450D4B0310C0308271AD8EFF683CE2149782852F3835'
        }
        foreach ($name in $hashes.Keys) {
            $dir = Join-Path $signerDir $name
            New-Item -ItemType Directory -Force $dir | Out-Null
            $archive = "$dir.tgz"
            Invoke-WebRequest "https://registry.npmjs.org/@tauri-apps/$name/-/$name-2.12.3.tgz" -OutFile $archive
            if ((Get-FileHash $archive -Algorithm SHA512).Hash -ne $hashes[$name]) { throw 'Signer hash mismatch' }
            tar -xf $archive -C $dir --strip-components 1
        }
    }
    Sign {
        if (!$env:TAURI_SIGNING_PRIVATE_KEY) { throw 'Missing updater signing key' }
        node "$signerDir/cli/tauri.js" signer sign --app-version $version $setup | Out-Null
        if (!(Test-Path "$setup.sig")) { throw 'Missing updater signature' }
    }
    Verify {
        $platform = @{
            url = "https://github.com/mightyidler/Jack/releases/download/$tag/$file"
            signature = (Get-Content "$setup.sig" -Raw).Trim()
        }
        @{
            version = $version
            pub_date = [DateTime]::UtcNow.ToString('o')
            notes = (Get-Content docs/release-notes.md -Raw).Trim()
            platforms = @{ 'windows-x86_64' = $platform; 'windows-x86_64-nsis' = $platform }
        } | ConvertTo-Json -Depth 5 | Set-Content artifacts/latest.json -Encoding utf8NoBOM
        $result = cargo test --locked --bin JACK -- updater::tests::check_release_assets --ignored --exact
        $result
        if (!($result -match 'test result: ok\. 1 passed;')) { throw 'Signature verification did not run' }
    }
    Publish {
        $assets = @($setup, "$setup.sig", 'artifacts/latest.json')
        $draft = Join-Path $env:RUNNER_TEMP 'jack-uploaded'
        # Use the existing tag for the release. Supplying a non-default SHA as
        # target_commitish can require workflow-write permission on GitHub.
        $tagCommit = gh api "repos/mightyidler/Jack/commits/refs/tags/$tag" --jq .sha
        if (!$env:GITHUB_SHA -or $tagCommit -cne $env:GITHUB_SHA) { throw 'Release tag moved after build' }
        gh release create $tag @assets --repo mightyidler/Jack --verify-tag --target main --draft --title "JACK $version" --notes-file docs/release-notes.md
        gh release download $tag --repo mightyidler/Jack --dir $draft
        foreach ($asset in $assets) {
            $uploaded = Join-Path $draft (Split-Path $asset -Leaf)
            if ((Get-FileHash $uploaded).Hash -ne (Get-FileHash $asset).Hash) { throw "Draft differs from $asset" }
        }
        gh release edit $tag --repo mightyidler/Jack --draft=false --latest
    }
}
