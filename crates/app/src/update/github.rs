use std::{path::Path, time::Duration};

use reqwest::{header::ACCEPT, redirect::Policy, Client, Response, StatusCode, Url};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncWriteExt, BufWriter};

const LATEST: &str = "https://api.github.com/repos/Ling-OuO/zhouzhou-native/releases/latest";
const RELEASES: &str = "https://github.com/Ling-OuO/zhouzhou-native/releases";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MAX_METADATA: u64 = 1024 * 1024;
const MAX_ARCHIVE: u64 = 512 * 1024 * 1024;
const MAX_CHECKSUM: u64 = 4096;

#[derive(Clone, Debug)]
pub(super) struct Release {
    pub version: String,
    archive: Asset,
    checksum: Option<Asset>,
}

#[derive(Clone, Debug)]
struct Asset {
    url: String,
    size: u64,
    sha256: Option<String>,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    state: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

fn client(redirect: Policy) -> Result<Client, String> {
    Client::builder()
        .user_agent(concat!("zhouzhou-native/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .redirect(redirect)
        .referer(false)
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| "无法初始化 GitHub 更新连接".to_owned())
}

fn is_release_cdn(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && matches!(
            url.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
}

fn network_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "连接 GitHub 超时，请稍后重试".to_owned()
    } else if error.is_redirect() {
        "已拦截非官方更新下载地址".to_owned()
    } else {
        "无法从 GitHub 获取更新，请检查网络连接".to_owned()
    }
}

async fn request(
    client: &Client,
    url: &str,
    accept: &str,
    timeout: Duration,
) -> Result<Response, String> {
    let response = client
        .get(url)
        .header(ACCEPT, accept)
        .timeout(timeout)
        .send()
        .await
        .map_err(network_error)?;
    match response.status() {
        StatusCode::OK => Ok(response),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            Err("GitHub 限制了访问，请稍后重试".to_owned())
        }
        StatusCode::NOT_FOUND => Err("未找到对应的 GitHub 发布版本或附件".to_owned()),
        status => Err(format!("GitHub 请求失败（HTTP {}）", status.as_u16())),
    }
}

async fn read_bounded(mut response: Response, limit: u64) -> Result<Vec<u8>, String> {
    if response
        .content_length()
        .is_some_and(|length| length > limit)
    {
        return Err("GitHub 更新信息超过大小限制".to_owned());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if bytes.len() as u64 + chunk.len() as u64 > limit {
            return Err("GitHub 更新信息超过大小限制".to_owned());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(super) async fn check() -> Result<Option<Release>, String> {
    let client = client(Policy::none())?;
    let response = request(
        &client,
        LATEST,
        "application/vnd.github+json",
        Duration::from_secs(15),
    )
    .await?;
    let bytes = read_bounded(response, MAX_METADATA).await?;
    parse_release(&bytes, CURRENT)
}

fn is_newer(version: &str, current: &str) -> Result<bool, String> {
    let remote = Version::parse(version).map_err(|_| "GitHub 发布版本号无效")?;
    if !remote.pre.is_empty() || !remote.build.is_empty() {
        return Err("更新版本号必须是正式版数字版本".to_owned());
    }
    let local = Version::parse(current).map_err(|_| "当前程序版本号无效")?;
    Ok(remote.cmp_precedence(&local).is_gt())
}

fn archive_name(version: &str) -> String {
    format!("zhouzhou-native-v{version}-windows-x64.zip")
}

fn parse_release(bytes: &[u8], current: &str) -> Result<Option<Release>, String> {
    let release: GithubRelease =
        serde_json::from_slice(bytes).map_err(|_| "无法解析 GitHub 发布信息")?;
    let tag = &release.tag_name;
    if release.draft || release.prerelease || release.html_url != format!("{RELEASES}/tag/{tag}") {
        return Err("GitHub 发布信息与官方稳定版不符".to_owned());
    }
    let version = tag.strip_prefix('v').ok_or("GitHub 发布标签无效")?;
    if !is_newer(version, current)? {
        return Ok(None);
    }
    let name = archive_name(version);
    let archive = release
        .asset(&name, MAX_ARCHIVE)?
        .ok_or("该版本缺少 Windows x64 更新包")?;
    let checksum = release.asset(&format!("{name}.sha256"), MAX_CHECKSUM)?;
    if archive.sha256.is_none() && checksum.is_none() {
        return Err("更新包缺少 SHA-256 校验信息".to_owned());
    }
    Ok(Some(Release {
        version: version.to_owned(),
        archive,
        checksum,
    }))
}

impl GithubRelease {
    fn asset(&self, name: &str, limit: u64) -> Result<Option<Asset>, String> {
        let mut matches = self.assets.iter().filter(|asset| asset.name == name);
        let Some(asset) = matches.next() else {
            return Ok(None);
        };
        let url = format!("{RELEASES}/download/{}/{name}", self.tag_name);
        if matches.next().is_some()
            || asset.state != "uploaded"
            || asset.browser_download_url != url
        {
            return Err("GitHub 更新附件重复、未就绪或来源无效".to_owned());
        }
        if !(1..=limit).contains(&asset.size) {
            return Err("GitHub 更新附件大小异常".to_owned());
        }
        let sha256 = asset
            .digest
            .as_deref()
            .map(|digest| {
                parse_hash(
                    digest
                        .strip_prefix("sha256:")
                        .ok_or("更新附件摘要算法无效")?,
                )
            })
            .transpose()?;
        Ok(Some(Asset {
            url,
            size: asset.size,
            sha256,
        }))
    }
}

fn parse_hash(value: &str) -> Result<String, String> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("SHA-256 校验值格式无效".to_owned());
    }
    Ok(value.to_ascii_lowercase())
}

fn parse_checksum(bytes: &[u8], name: &str) -> Result<String, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "更新校验文件编码无效")?;
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let (hash, file) = lines
        .next()
        .and_then(|line| line.split_once(' '))
        .ok_or("更新校验文件格式无效")?;
    if lines.next().is_some() || file.strip_prefix([' ', '*']) != Some(name) {
        return Err("更新校验文件与更新包名称不符".to_owned());
    }
    parse_hash(hash)
}

async fn expected_hash(client: &Client, release: &Release) -> Result<String, String> {
    let Some(checksum) = &release.checksum else {
        return release
            .archive
            .sha256
            .clone()
            .ok_or_else(|| "更新包缺少 SHA-256 校验值".to_owned());
    };
    let response = request(
        client,
        &checksum.url,
        "application/octet-stream",
        Duration::from_secs(30),
    )
    .await?;
    let bytes = read_bounded(response, checksum.size).await?;
    verify_checksum(release, checksum, &bytes)
}

fn verify_checksum(release: &Release, checksum: &Asset, bytes: &[u8]) -> Result<String, String> {
    if bytes.len() as u64 != checksum.size
        || checksum
            .sha256
            .as_ref()
            .is_some_and(|hash| *hash != format!("{:x}", Sha256::digest(bytes)))
    {
        return Err("更新校验文件已损坏，请重新检查更新".to_owned());
    }
    let hash = parse_checksum(bytes, &archive_name(&release.version))?;
    if release
        .archive
        .sha256
        .as_deref()
        .is_some_and(|value| value != hash)
    {
        return Err("GitHub 摘要与发布的 SHA-256 校验值不一致".to_owned());
    }
    Ok(hash)
}

pub(super) async fn download(
    release: &Release,
    destination: &Path,
    progress: impl Fn(u8) + Send + Sync,
) -> Result<(), String> {
    if !is_newer(&release.version, CURRENT)? {
        return Err("只能下载比当前版本更新的正式版".to_owned());
    }
    let client = client(Policy::custom(|attempt| {
        if attempt.previous().len() == 1 && is_release_cdn(attempt.url()) {
            attempt.follow()
        } else {
            attempt.error("invalid GitHub release redirect")
        }
    }))?;
    progress(0);
    let hash = expected_hash(&client, release).await?;
    let response = request(
        &client,
        &release.archive.url,
        "application/octet-stream",
        Duration::from_secs(600),
    )
    .await?;
    save_archive(response, destination, release.archive.size, &hash, progress).await
}

async fn save_archive(
    mut response: Response,
    destination: &Path,
    size: u64,
    expected: &str,
    progress: impl Fn(u8),
) -> Result<(), String> {
    if response
        .content_length()
        .is_some_and(|length| length != size)
    {
        return Err("更新包大小与发布信息不符，请重新检查更新".to_owned());
    }
    // Keep partial and unverified data private, including when this future is cancelled.
    let parent = destination.parent().ok_or("更新包保存路径无效")?;
    let (file, path) = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| format!("无法创建更新临时文件：{error}"))?
        .into_parts();
    let mut writer = BufWriter::new(tokio::fs::File::from_std(file));
    let mut hasher = Sha256::new();
    let mut received = 0_u64;
    let mut last = 0;
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        received += chunk.len() as u64;
        if received > size {
            return Err("更新包超过发布大小".to_owned());
        }
        writer
            .write_all(&chunk)
            .await
            .map_err(|error| format!("写入更新包失败：{error}"))?;
        hasher.update(&chunk);
        let percent = (received * 100 / size).min(99) as u8;
        if percent > last {
            last = percent;
            progress(percent);
        }
    }
    if received != size {
        return Err("更新包下载不完整，请重试".to_owned());
    }
    if format!("{:x}", hasher.finalize()) != expected {
        return Err("更新包 SHA-256 校验失败，请重新检查更新".to_owned());
    }
    writer
        .flush()
        .await
        .map_err(|error| format!("保存更新包失败：{error}"))?;
    drop(writer);
    path.persist_noclobber(destination)
        .map_err(|error| format!("无法保存更新包：{}", error.error))?;
    progress(100);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::cell::RefCell;

    const HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    const NAME: &str = "zhouzhou-native-v0.1.10-windows-x64.zip";

    fn fixture() -> Value {
        let url = format!("{RELEASES}/download/v0.1.10/{NAME}");
        json!({
            "tag_name": "v0.1.10",
            "html_url": format!("{RELEASES}/tag/v0.1.10"),
            "draft": false,
            "prerelease": false,
            "assets": [
                { "name": NAME, "browser_download_url": url, "state": "uploaded",
                  "size": 3, "digest": format!("sha256:{HASH}") },
                { "name": format!("{NAME}.sha256"), "browser_download_url": format!("{url}.sha256"),
                  "state": "uploaded", "size": HASH.len() + NAME.len() + 3 }
            ]
        })
    }

    fn select(value: &Value) -> Result<Option<Release>, String> {
        parse_release(value.to_string().as_bytes(), "0.1.4")
    }

    #[test]
    fn compares_stable_versions_before_requiring_assets() {
        assert_eq!(select(&fixture()).unwrap().unwrap().version, "0.1.10");
        for tag in ["v0.1.1", "v0.1.4"] {
            let mut data = fixture();
            data["tag_name"] = json!(tag);
            data["html_url"] = json!(format!("{RELEASES}/tag/{tag}"));
            data["assets"] = json!([]);
            assert!(select(&data).unwrap().is_none());
        }
        for tag in ["0.2.0", "v0.2.0-rc.1", "v0.2.0+build", "v0.2.0/other"] {
            let mut data = fixture();
            data["tag_name"] = json!(tag);
            data["html_url"] = json!(format!("{RELEASES}/tag/{tag}"));
            assert!(select(&data).is_err());
        }
        for field in ["prerelease", "draft"] {
            let mut data = fixture();
            data[field] = json!(true);
            assert!(select(&data).is_err());
        }
    }

    #[test]
    fn rejects_ambiguous_or_foreign_assets_and_invalid_metadata() {
        for (field, value) in [
            ("name", json!("zhouzhou-native-v0.1.10-windows-arm64.zip")),
            (
                "browser_download_url",
                json!(format!(
                    "https://github.com/other/repo/releases/download/v0.1.10/{NAME}"
                )),
            ),
            ("state", json!("starter")),
            ("size", json!(MAX_ARCHIVE + 1)),
            ("size", json!(0)),
            ("digest", json!("sha256:abcd")),
        ] {
            let mut data = fixture();
            data["assets"][0][field] = value;
            assert!(select(&data).is_err(), "{field}");
        }
        let mut data = fixture();
        data["assets"][1] = data["assets"][0].clone();
        assert!(select(&data).is_err());
        let mut data = fixture();
        data["html_url"] = json!("https://github.com/other/repo/releases/tag/v0.1.10");
        assert!(select(&data).is_err());
    }

    #[test]
    fn requires_one_checksum_source_and_checks_agreement() {
        let mut data = fixture();
        let sidecar = format!("{HASH}  {NAME}\n");
        let release = select(&data).unwrap().unwrap();
        let asset = release.checksum.as_ref().unwrap();
        assert_eq!(
            verify_checksum(&release, asset, sidecar.as_bytes()).unwrap(),
            HASH
        );
        let mismatch = format!("{}  {NAME}\n", "0".repeat(64));
        assert!(verify_checksum(&release, asset, mismatch.as_bytes()).is_err());
        assert!(parse_checksum(sidecar.as_bytes(), "another.zip").is_err());
        assert!(parse_checksum(sidecar.repeat(2).as_bytes(), NAME).is_err());
        data["assets"][0]["digest"] = Value::Null;
        assert!(select(&data).unwrap().is_some());
        data["assets"].as_array_mut().unwrap().pop();
        assert!(select(&data).is_err());
        data["assets"][0]["digest"] = json!(format!("sha256:{HASH}"));
        assert!(select(&data).unwrap().is_some());
    }

    #[test]
    fn only_follows_https_release_cdn_redirects() {
        assert!(is_release_cdn(
            &Url::parse("https://release-assets.githubusercontent.com/a?sig=b").unwrap()
        ));
        for url in [
            "http://release-assets.githubusercontent.com/a",
            "https://release-assets.githubusercontent.com.example.org/a",
            "https://github.com@objects.githubusercontent.com/a",
            "https://objects.githubusercontent.com:8443/a",
            "https://127.0.0.1/a",
        ] {
            assert!(!is_release_cdn(&Url::parse(url).unwrap()));
        }
    }

    #[tokio::test]
    async fn publishes_only_verified_bytes_and_preserves_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join(NAME);
        let response = |body: &'static str| Response::from(axum::http::Response::new(body));
        let values = RefCell::new(Vec::new());
        let progress = |value| values.borrow_mut().push(value);
        for body in ["bad", "ab", "abcd"] {
            assert!(
                save_archive(response(body), &destination, 3, HASH, progress)
                    .await
                    .is_err()
            );
            assert_eq!(dir.path().read_dir().unwrap().count(), 0);
            assert!(!values.borrow().contains(&100));
        }
        save_archive(response("abc"), &destination, 3, HASH, progress)
            .await
            .unwrap();
        assert_eq!(values.borrow().last(), Some(&100));
        assert_eq!(std::fs::read(&destination).unwrap(), b"abc");
        std::fs::write(&destination, b"keep").unwrap();
        assert!(
            save_archive(response("abc"), &destination, 3, HASH, progress)
                .await
                .is_err()
        );
        assert_eq!(std::fs::read(&destination).unwrap(), b"keep");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
}
