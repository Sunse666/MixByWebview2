# Serves three same-origin pages, one nested inside the next, and one MV3 probe extension.
#
# Used to measure M0 experiments E1 and E3 with the shipped binary's own hooks:
#
#   powershell -File scripts\test-frame-server.ps1          # leave running
#   $env:MIX_DEBUG=1; $env:MIX_FRAME_TEST=1
#   $env:MIX_FRAME_URL=http://127.0.0.1:18081/outer.html
#   cargo run --manifest-path src-tauri/Cargo.toml
#
# The answer appears in the log as `frame test ...: {...}`. `keys` per frame is E3 (does the
# injected script reach subframes); `contentScript` and `runtimeId` are E1 (does an MV3
# content script run, and is `chrome.runtime` there).
#
# The frames have to be same-origin for the parent to read the marker out of them, so they
# are served from one host rather than as file:// urls. Pass -Extension to also write the
# probe extension into the drop folder the app scans.
param(
    [int]$Port = 18081,
    [string]$Root = "$PSScriptRoot\..\src-tauri\target\debug\UserData\frame-test",
    [switch]$Extension
)

$pages = @{
    "outer.html" = '<html><body><p>outer</p><iframe src="mid.html"></iframe></body></html>'
    "mid.html"   = '<html><body><p>mid</p><iframe src="inner.html"></iframe></body></html>'
    "inner.html" = '<html><body><p>nested</p></body></html>'
}
New-Item -ItemType Directory -Path $Root -Force | Out-Null
foreach ($name in $pages.Keys) {
    [IO.File]::WriteAllText((Join-Path $Root $name), $pages[$name], (New-Object System.Text.UTF8Encoding($false)))
}

if ($Extension) {
    $crx = Join-Path (Split-Path $Root -Parent | Split-Path -Parent) "crx\m0-probe-ext"
    New-Item -ItemType Directory -Path $crx -Force | Out-Null
    $manifest = @'
{
  "manifest_version": 3,
  "name": "M0 probe",
  "version": "1.0",
  "description": "Proves an MV3 content script runs inside a page this app opened.",
  "content_scripts": [
    { "matches": ["<all_urls>"], "js": ["probe.js"], "run_at": "document_start" }
  ]
}
'@
    $probe = @'
// Runs in the page's world before its own scripts run. It records what it can see as a DOM
// attribute, because a content script has no other way to answer a question asked later.
document.documentElement.setAttribute("data-m0-probe", "ran");
try {
  document.documentElement.setAttribute("data-m0-runtime", chrome.runtime.id ? "id:" + chrome.runtime.id : "no-id");
} catch (e) {
  document.documentElement.setAttribute("data-m0-runtime", "no-chrome");
}
'@
    [IO.File]::WriteAllText((Join-Path $crx "manifest.json"), $manifest, (New-Object System.Text.UTF8Encoding($false)))
    [IO.File]::WriteAllText((Join-Path $crx "probe.js"), $probe, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "probe extension written to $crx"
}

$listener = New-Object System.Net.HttpListener
$listener.Prefixes.Add("http://127.0.0.1:$Port/")
$listener.Start()
Write-Host "serving $Root on http://127.0.0.1:$Port/outer.html"

while ($listener.IsListening) {
    try { $context = $listener.GetContext() } catch { break }
    $response = $context.Response
    $name = [IO.Path]::GetFileName($context.Request.Url.AbsolutePath)
    if (-not $name) { $name = "outer.html" }
    $path = Join-Path $Root $name
    if (Test-Path $path) {
        $body = [IO.File]::ReadAllBytes($path)
        $response.ContentType = "text/html; charset=utf-8"
        $response.ContentLength64 = $body.Length
        $response.OutputStream.Write($body, 0, $body.Length)
    } else {
        $response.StatusCode = 404
    }
    $response.Close()
}
