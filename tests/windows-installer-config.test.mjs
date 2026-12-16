import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';

const read = path => readFile(new URL(`../${path}`, import.meta.url), 'utf8');
const config = async () => JSON.parse(await read('src-tauri/tauri.conf.json'));

test('US1 aligns version and identity without updating the core version', async () => {
  const tauri = await config();
  const npm = JSON.parse(await read('package.json'));
  const npmLock = JSON.parse(await read('package-lock.json'));
  const cargo = await read('src-tauri/Cargo.toml');
  const cargoLock = await read('src-tauri/Cargo.lock');
  assert.deepEqual([tauri.version, npm.version, npmLock.version, npmLock.packages[''].version], Array(4).fill('1.0.0'));
  assert.match(cargo, /name = "meshcatalog-app"\nversion = "1\.0\.0"/);
  assert.match(cargoLock, /name = "meshcatalog-app"\nversion = "1\.0\.0"/);
  assert.match(cargoLock, /name = "meshcatalog-core"\nversion = "0\.1\.0"/);
  assert.deepEqual([tauri.productName, tauri.identifier], ['MeshCatalog', 'MeshCatalog']);
  assert.equal(tauri.mainBinaryName ?? cargo.match(/^name = "([^"]+)"/m)?.[1], 'meshcatalog-app');
});

test('US1 bundles only user NSIS with static CRT and no extra runtime modes', async () => {
  const { build, bundle } = await config();
  assert.equal(build.windows.staticVCRuntime, true);
  assert.equal(bundle.active, true);
  assert.deepEqual(bundle.targets, ['nsis']);
  assert.ok(!bundle.createUpdaterArtifacts);
  assert.ok(!bundle.windows.bundleVCRuntime);
  assert.deepEqual(bundle.windows.webviewInstallMode, { type: 'downloadBootstrapper', silent: true });
  assert.equal(bundle.windows.minimumWebview2Version, undefined);
  assert.equal(bundle.windows.nsis.minimumWebview2Version, undefined);
  assert.equal(bundle.windows.nsis.installMode, 'currentUser');
  assert.deepEqual(bundle.windows.nsis.languages, ['Italian']);
  assert.equal(bundle.windows.nsis.template, 'windows/installer.nsi');
});

test('US1 installer keeps writes downstream of preflight and limits payload and removal', async () => {
  const template = await read('src-tauri/windows/installer.nsi');
  const install = template.match(/^Section "Install"\r?\n([\s\S]*?)^SectionEnd/m)?.[1];
  const uninstall = template.match(/^Section "Uninstall"\r?\n([\s\S]*?)^SectionEnd/m)?.[1];
  assert.ok(install && uninstall);
  assert.match(template, /RequestExecutionLevel user/);
  assert.match(template, /\$LOCALAPPDATA\\Programs\\\$\{PRODUCT\}/);
  assert.match(template, /\$SMPROGRAMS != "\$\{PROGRAMS\}"/);
  assert.match(template, /StrCpy \$Shortcut "\$\{PROGRAMS\}\\\$\{PRODUCT\}\.lnk"/);
  assert.doesNotMatch(template, /MUI_(UN)?PAGE_DIRECTORY|RMDir\s+\/r\b|\$LOCALAPPDATA\\(MeshCatalog|\$\{PRODUCT\})\b/i);
  assert.match(install, /Call CheckDestination[\s\S]*Call EnsureWebView2[\s\S]*Call CheckDestination[\s\S]*File \/oname=.+\{\{main_binary_path\}\}[\s\S]*WriteRegStr HKCU.+DisplayName/m);
  assert.equal(template.match(/^\s*File /gm)?.length, 1);
  assert.deepEqual([...uninstall.matchAll(/^  Delete (.+)$/gm)].map(([, path]) => path), [
    '"$INSTDIR\\${APP}"', '"$Shortcut"', '"$INSTDIR\\${REMOVE}"',
  ]);
  assert.match(uninstall, /Call un\.CheckDestination[\s\S]*Delete [\s\S]*RegDeleteKeyW\(p 0x80000001/);
  assert.ok(uninstall.indexOf('RegDeleteKeyW(') < uninstall.indexOf('Delete "$INSTDIR\\${REMOVE}"'),
    'retain the uninstaller when removing the registry key fails');
  assert.doesNotMatch(install, /Exec[^\n]*[Uu]ninstall/);
  assert.doesNotMatch(template, /RmShutdown|TerminateProcess|taskkill|\/REBOOTOK/i);
  assert.match(template, /Function \.onInit[\s\S]*StrCpy \$INSTDIR "\$LOCALAPPDATA\\Programs\\\$\{PRODUCT\}"[\s\S]*Call CheckDestination/);
  assert.match(template, /Function un\.onInit[\s\S]*\$INSTDIR != "\$LOCALAPPDATA\\Programs\\\$\{PRODUCT\}"[\s\S]*Call un\.CheckDestination/);
  assert.match(template, /CheckRegistration "MeshCatalogOwner"[\s\S]*CheckRegistration "InstallLocation"[\s\S]*Call \$\{prefix\}CheckAppClosed/);
  // NSIS GetFullPathName returns an empty string for a not-yet-created directory.
  assert.match(template, /GetFullPathNameW\(w r0,[^\n]*[\s\S]*Call \$\{prefix\}ReadAttributes/);
  assert.match(template, /GetFinalPathNameByHandleW/);
  assert.match(template, /GetFileInformationByHandleEx/);
  const webview = template.match(/Function EnsureWebView2\r?\n([\s\S]*?)FunctionEnd/)?.[1];
  assert.match(webview, /Call DetectWebView2[\s\S]*Call InstallMicrosoftBootstrapper[\s\S]*Call DetectWebView2[\s\S]*Abort/);
  assert.match(template, /Invoke-WebRequest[\s\S]*Get-AuthenticodeSignature[\s\S]*Valid[\s\S]*Microsoft Corporation[\s\S]*Start-Process/);
});
