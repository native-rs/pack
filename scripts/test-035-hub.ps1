#Requires -Version 7.3
param([Parameter(Mandatory)][string]$Package)
$ErrorActionPreference='Stop'
if(!$IsWindows -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:GITHUB_REF -cne 'refs/heads/qa/pack-035-release-candidate-r2'){throw 'Only the disposable Pack RC runner may run this QA'}
if((git -C checked-hub rev-parse HEAD) -cne '9ac4dbedaa47999aed4353c8c42ba763c0b096a1'){throw 'Hub tag commit changed'}
$qa=(New-Item -ItemType Directory -Path "$env:RUNNER_TEMP/Pack Hub resolver lab").FullName
$out=(New-Item -ItemType Directory -Path "$pwd/pack-035-hub").FullName
$rc=(Get-Item -LiteralPath $Package).FullName
$env:PACK_RC_BYTES=[string](Get-Item -LiteralPath $rc).Length
$env:PACK_RC_SHA=(Get-FileHash -LiteralPath $rc -Algorithm SHA256).Hash.ToLowerInvariant()
# Test-only caller. Actual production target discovery, read-only client and version selector stay untouched.
$extra=@'

#[cfg(all(test, windows))]
mod pack_035_disposable_selector {
    use super::*;
    #[test]
    fn production_selector_installed_state() {
        let local = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
        let expected = std::env::var("PACK_RC_INSTALLED").unwrap();
        let rc_digest = std::env::var("PACK_RC_SHA").unwrap();
        let rc_bytes: u64 = std::env::var("PACK_RC_BYTES").unwrap().parse().unwrap();
        let c = native_contracts::runtime::Catalog::new(local).unwrap();
        let installed = crate::versions::target(&c, "native.pack").expect("real installed marker, executable, ARP");
        assert_eq!(installed.version, expected);
        assert_eq!(installed.channel, Channel::Preview);
        let client=Client::new();
        // This is the actual anonymous live public feed. .3.5 must NOT appear before publication.
        assert!(client.check(&installed).unwrap().is_none());
        let previous=Target{version:"0.3.3".into(),..installed.clone()};
        let live=client.check(&previous).unwrap().unwrap();
        assert_eq!(live.version,"0.3.4");
        assert_eq!(live.sha256,"d83aa632864b503f84b52d7180ed5d9b5c93e38bf77ad87d3d1532074d1ecee7");
        // Unpublished candidate only: append explicitly synthetic release metadata, never download a pretend asset.
        let mut rows: Vec<serde_json::Value>=serde_json::from_slice(client.feeds.borrow().get("pack").unwrap()).unwrap();
        let name="Pack-Preview-Setup-0.3.5-x64.exe";
        rows.insert(0,serde_json::json!({"draft":false,"prerelease":false,"tag_name":"v0.3.5",
            "assets":[{"name":name,"id":1,"state":"uploaded","size":rc_bytes,"digest":format!("sha256:{rc_digest}")}]}));
        let offer=select(&installed,serde_json::to_vec(&rows).unwrap().as_slice()).unwrap();
        match expected.as_str() {
            "0.3.4" => {let o=offer.unwrap();assert_eq!(o.version,"0.3.5");assert_eq!(o.name,name);assert_eq!(o.sha256,rc_digest);
                assert_eq!(o.size,rc_bytes);assert!(!o.fresh && !o.migration);
                rows[0]["assets"][0]["digest"]=serde_json::Value::Null;
                assert!(select(&installed,serde_json::to_vec(&rows).unwrap().as_slice()).is_err());},
            "0.3.5" => assert!(offer.is_none()),
            _ => panic!("unexpected installed baseline"),
        }
    }
}
'@
Add-Content -LiteralPath ./checked-hub/src/releases.rs -Value $extra -Encoding utf8NoBOM
$standalone=Join-Path $env:RUNNER_TEMP 'Hub tag standalone'
[IO.Directory]::Move((Resolve-Path -LiteralPath 'checked-hub').Path,$standalone)
$art=@(cargo +1.100.1 test --manifest-path "$standalone/Cargo.toml" --locked --bin Hub --no-run --message-format json | ForEach-Object {
  $row=ConvertFrom-Json $_
  if($row.reason -eq 'compiler-artifact' -and $row.target.name -ceq 'Hub' -and $row.profile.test -and $row.executable){$row.executable}
})
if($LASTEXITCODE -ne 0 -or $art.Count -ne 1){throw 'Cannot identify Hub release-source test binary'}
$test=$art[0]
$bin=Join-Path $qa 'Programs/native/Pack Preview'
$arp='HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\native.Pack.Preview_is1'
if(Test-Path $arp){throw 'Foreign Pack ARP exists'}
$old=Join-Path $qa 'old.exe'
Invoke-WebRequest -Uri 'https://github.com/native-rs/pack/releases/download/v0.3.4/Pack-Preview-Setup-0.3.4-x64.exe' -OutFile $old -TimeoutSec 60
if((Get-FileHash -LiteralPath $old).Hash -cne 'D83AA632864B503F84B52D7180ED5D9B5C93E38BF77AD87D3D1532074D1ECEE7'){throw 'Public setup integrity mismatch'}
$previous=$env:LOCALAPPDATA
$env:LOCALAPPDATA=$qa
$checks=@()
try {
 foreach($phase in @(@{v='0.3.4';exe=$old},@{v='0.3.5';exe=$rc})){
  $proc=Start-Process -FilePath $phase.exe -ArgumentList @('/silent',('/dir="{0}"' -f $bin)) -Wait -PassThru
  if($proc.ExitCode -ne 0 -or (Get-ItemProperty $arp).DisplayVersion -cne $phase.v){throw "Wrong installed Pack ($($phase.v))"}
  $env:PACK_RC_INSTALLED=$phase.v
  $output=& $test --exact 'releases::pack_035_disposable_selector::production_selector_installed_state' --nocapture
  $output | Write-Host
  if($LASTEXITCODE -ne 0 -or !($output -match '1 passed; 0 failed')){throw 'Actual production selector check failed'}
  $checks+=@{installed=$phase.v; live_latest='0.3.4'; future_record='synthetic'; future_offer=($phase.v -ceq '0.3.4')}
 }
 @{hub_tag='v0.6.12';hub_commit='9ac4dbedaa47999aed4353c8c42ba763c0b096a1';executable_sha256=$env:PACK_RC_SHA;checks=$checks} | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath "$out/hub.json" -Encoding utf8NoBOM
} finally {
 $uninstall=Join-Path $bin 'Uninstall.exe'
 if(Test-Path -LiteralPath $uninstall){Start-Process -FilePath $uninstall -ArgumentList '/silent' -Wait}
 $env:LOCALAPPDATA=$previous
}
