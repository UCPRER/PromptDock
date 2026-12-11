use crate::data::{self, AppData};
use reqwest::{
    blocking::Client,
    header::{CONTENT_TYPE, ETAG, IF_MATCH, IF_NONE_MATCH},
    redirect::Policy,
    StatusCode, Url,
};
use serde::{Deserialize, Serialize};
use std::{io::Read, path::Path, time::Duration};
pub const LIMIT: u64 = 10 * 1024 * 1024;
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredConfig {
    pub url: String,
    pub username: String,
    #[serde(default)]
    sealed_password: Vec<u8>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicConfig {
    pub url: String,
    pub username: String,
    pub has_password: bool,
}
#[derive(Deserialize)]
pub struct ConfigInput {
    pub url: String,
    pub username: String,
    pub password: Option<String>,
}
impl StoredConfig {
    pub fn public(&self) -> PublicConfig {
        PublicConfig {
            url: self.url.clone(),
            username: self.username.clone(),
            has_password: !self.sealed_password.is_empty(),
        }
    }
    pub fn password(&self) -> Result<String, String> {
        if self.sealed_password.is_empty() {
            return Ok(String::new());
        }
        String::from_utf8(unseal(&self.sealed_password)?)
            .map_err(|_| "WebDAV 密码无法读取，请重新保存。".into())
    }
}
pub fn load(path: &Path) -> Result<StoredConfig, String> {
    if !path.exists() {
        return Ok(StoredConfig::default());
    }
    let raw = std::fs::read(path).map_err(|_| "无法读取 WebDAV 设置。")?;
    serde_json::from_slice(&raw).map_err(|_| "WebDAV 设置文件损坏，请重新配置。".into())
}
pub fn save(path: &Path, input: ConfigInput) -> Result<PublicConfig, String> {
    let url = validate_url(&input.url)?.to_string();
    if input.username.len() > 1024 || input.password.as_ref().is_some_and(|v| v.len() > 8192) {
        return Err("WebDAV 账号或密码过长。".into());
    }
    let old = load(path).unwrap_or_default();
    if input.password.is_none()
        && !old.sealed_password.is_empty()
        && (url != old.url || input.username != old.username)
    {
        return Err("修改 WebDAV 地址或用户名后，请重新输入密码。".into());
    }
    let sealed_password = match input.password {
        None => old.sealed_password,
        Some(value) if value.is_empty() => vec![],
        Some(value) => seal(value.as_bytes())?,
    };
    let config = StoredConfig {
        url,
        username: input.username,
        sealed_password,
    };
    data::write_file(
        path,
        &serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?,
    )?;
    Ok(config.public())
}
pub fn validate_url(value: &str) -> Result<Url, String> {
    if value.len() > 4096 {
        return Err("WebDAV 地址过长。".into());
    }
    let url = Url::parse(value.trim()).map_err(|_| "请输入完整的 WebDAV 文件地址。")?;
    if !["http", "https"].contains(&url.scheme())
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path().ends_with('/')
    {
        return Err("请输入 HTTP(S) 文件地址（如 /dav/PromptDock.json），不要包含账号、查询参数或目录结尾。".into());
    }
    Ok(url)
}
pub fn parse(bytes: &[u8]) -> Result<AppData, String> {
    if bytes.len() as u64 > LIMIT {
        return Err("配置文件不能超过 10 MB。".into());
    }
    let mut data: AppData =
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
            .map_err(|_| "文件不是有效的 PromptDock JSON 配置。")?;
    data.normalize_categories()?;
    data::validate(&data)?;
    Ok(data)
}
pub struct Remote {
    pub data: AppData,
    pub etag: Option<String>,
}
pub struct Connection {
    client: Client,
    url: Url,
    username: String,
    password: String,
}
impl Connection {
    pub fn new(config: &StoredConfig) -> Result<Self, String> {
        Ok(Self {
            url: validate_url(&config.url)?,
            username: config.username.clone(),
            password: config.password()?,
            client: Client::builder()
                .redirect(Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(30))
                .user_agent(concat!("PromptDock/", env!("CARGO_PKG_VERSION")))
                .build()
                .map_err(|_| "无法初始化 WebDAV 网络连接。")?,
        })
    }
    pub fn get(&self) -> Result<Option<Remote>, String> {
        let response = self
            .client
            .get(self.url.clone())
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .map_err(network_error)?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        check_status(response.status())?;
        if response.content_length().is_some_and(|len| len > LIMIT) {
            return Err("远端配置文件超过 10 MB。".into());
        }
        let etag = response
            .headers()
            .get(ETAG)
            .and_then(|s| s.to_str().ok())
            .filter(|s| s.starts_with('"') && s.ends_with('"'))
            .map(str::to_owned);
        let mut bytes = Vec::new();
        response
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "读取远端文件失败，请重试。")?;
        Ok(Some(Remote {
            data: parse(&bytes)?,
            etag,
        }))
    }
    pub fn put(
        &self,
        data: &AppData,
        previous: Option<&Remote>,
        allow_unversioned: bool,
    ) -> Result<(), String> {
        data::validate(data)?;
        let bytes = serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("配置文件超过 10 MB，未上传。".into());
        }
        let mut request = self
            .client
            .put(self.url.clone())
            .basic_auth(&self.username, Some(&self.password))
            .header(CONTENT_TYPE, "application/json; charset=utf-8")
            .body(bytes);
        request = match previous {
            None => request.header(IF_NONE_MATCH, "*"),
            Some(Remote {
                etag: Some(etag), ..
            }) => request.header(IF_MATCH, etag),
            Some(_) if allow_unversioned => request.header(IF_MATCH, "*"),
            Some(_) => {
                return Err(
                    "服务器未提供强 ETag，无法安全合并上传。请使用“上传覆盖”或“下载配置”。".into(),
                )
            }
        };
        let status = request.send().map_err(network_error)?.status();
        if matches!(status.as_u16(), 200 | 201 | 204) {
            return Ok(());
        }
        check_status(status)?;
        Err("服务器未确认完成文件写入，请检查服务状态后重试。".into())
    }
}
fn network_error(error: reqwest::Error) -> String {
    format!("WebDAV 连接失败：{}", error.without_url())
}
fn check_status(status: StatusCode) -> Result<(), String> {
    if status.is_success() {
        return Ok(());
    }
    let hint = match status.as_u16() {
        401 | 403 => "认证失败或权限不足，请检查用户名和应用专用密码。",
        409 => "远端目录不存在，请先在 WebDAV 服务中创建父目录。",
        412 => "远端文件已被另一设备修改，本次未覆盖。请重新同步。",
        301 | 302 | 303 | 307 | 308 => "服务器返回重定向，请填写最终的 WebDAV 文件地址。",
        _ => "请检查 WebDAV 文件地址及服务状态。",
    };
    Err(format!("WebDAV HTTP {}：{hint}", status.as_u16()))
}
#[cfg(windows)]
fn protect(bytes: &[u8], decrypt: bool) -> Result<Vec<u8>, String> {
    use std::{ffi::c_void, ptr};
    #[repr(C)]
    struct Blob {
        length: u32,
        bytes: *mut u8,
    }
    #[link(name = "crypt32")]
    unsafe extern "system" {
        fn CryptProtectData(
            input: *const Blob,
            description: *const u16,
            entropy: *const Blob,
            reserved: *const c_void,
            prompt: *const c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            input: *const Blob,
            description: *mut *mut u16,
            entropy: *const Blob,
            reserved: *const c_void,
            prompt: *const c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }
    let input = Blob {
        length: bytes.len() as u32,
        bytes: bytes.as_ptr() as *mut u8,
    };
    let mut output = Blob {
        length: 0,
        bytes: ptr::null_mut(),
    };
    let ok = unsafe {
        if decrypt {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                1,
                &mut output,
            )
        } else {
            CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                1,
                &mut output,
            )
        }
    };
    if ok == 0 {
        return Err("无法使用 Windows 加密服务，请重新输入 WebDAV 密码。".into());
    }
    let result =
        unsafe { std::slice::from_raw_parts(output.bytes, output.length as usize).to_vec() };
    unsafe {
        ptr::write_bytes(output.bytes, 0, output.length as usize);
        LocalFree(output.bytes.cast());
    }
    Ok(result)
}
#[cfg(windows)]
fn seal(bytes: &[u8]) -> Result<Vec<u8>, String> {
    protect(bytes, false)
}
#[cfg(windows)]
fn unseal(bytes: &[u8]) -> Result<Vec<u8>, String> {
    protect(bytes, true)
}
#[cfg(not(windows))]
fn seal(_bytes: &[u8]) -> Result<Vec<u8>, String> {
    Err("密码加密目前只支持 Windows。".into())
}
#[cfg(not(windows))]
fn unseal(_bytes: &[u8]) -> Result<Vec<u8>, String> {
    Err("密码解密目前只支持 Windows。".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpListener, thread};
    fn config(url: String) -> StoredConfig {
        StoredConfig {
            url,
            username: "fixture-user".into(),
            sealed_password: vec![],
        }
    }
    fn response(status: u16, headers: &str, body: &str) -> String {
        format!("HTTP/1.1 {status} Fixture\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",body.len())
    }
    fn server(
        script: Vec<(&'static str, Vec<&'static str>, String)>,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = thread::spawn(move || {
            for (method, headers, reply) in script {
                listener.set_nonblocking(true).unwrap();
                let started = std::time::Instant::now();
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(
                                started.elapsed() < Duration::from_secs(5),
                                "request was not received"
                            );
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(e) => panic!("{e}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut raw = vec![];
                let end = loop {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    raw.push(byte[0]);
                    assert!(raw.len() < 32768);
                    if raw.ends_with(b"\r\n\r\n") {
                        break raw.len();
                    }
                };
                let header = String::from_utf8_lossy(&raw).to_ascii_lowercase();
                assert!(header.starts_with(&format!("{} /prompts.json ", method.to_lowercase())));
                for expected in headers {
                    assert!(header.contains(expected), "missing header {expected}");
                }
                let length = header
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .map(|v| v.trim().parse::<usize>().unwrap())
                    .unwrap_or(0);
                raw.resize(end + length, 0);
                stream.read_exact(&mut raw[end..]).unwrap();
                if method == "PUT" {
                    let data = parse(&raw[end..]).unwrap();
                    assert_eq!(data.version, 1);
                    assert!(!String::from_utf8_lossy(&raw[end..]).contains("sealedPassword"));
                }
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        (format!("http://{address}/prompts.json"), worker)
    }
    fn json() -> String {
        serde_json::to_string(&AppData::seed()).unwrap()
    }
    #[test]
    fn url_rejects_embedded_passwords_directories_and_non_http() {
        for url in [
            "file:///tmp/test",
            "https://user:pass@example.com/config.json",
            "https://example.com/dav/",
            "https://example.com/config.json?password=x",
            "https://example.com/config.json#fragment",
            "invalid",
        ] {
            assert!(validate_url(url).is_err());
        }
        assert!(validate_url("https://example.com/dav/中文.json").is_ok());
    }
    #[test]
    fn remote_parser_accepts_old_backups_and_bom_but_rejects_bad_data() {
        let mut value = serde_json::to_value(AppData::seed()).unwrap();
        value.as_object_mut().unwrap().remove("categories");
        let mut raw = vec![0xef, 0xbb, 0xbf];
        raw.extend(serde_json::to_vec(&value).unwrap());
        assert_eq!(parse(&raw).unwrap().categories, vec!["默认"]);
        assert!(parse(b"<html>login required</html>").is_err());
        value["version"] = 2.into();
        assert!(parse(&serde_json::to_vec(&value).unwrap()).is_err());
        assert!(parse(&vec![b' '; LIMIT as usize + 1]).is_err());
    }
    #[test]
    fn missing_remote_is_created_with_if_none_match() {
        let (url, worker) = server(vec![
            ("GET", vec!["authorization: basic "], response(404, "", "")),
            (
                "PUT",
                vec!["if-none-match: *", "content-type: application/json"],
                response(201, "", ""),
            ),
        ]);
        let client = Connection::new(&config(url)).unwrap();
        assert!(client.get().unwrap().is_none());
        client.put(&AppData::seed(), None, false).unwrap();
        worker.join().unwrap();
    }
    #[test]
    fn existing_remote_is_updated_with_its_strong_etag() {
        let (url, worker) = server(vec![
            (
                "GET",
                vec![],
                response(200, "ETag: \"version1\"\r\n", &json()),
            ),
            ("PUT", vec!["if-match: \"version1\""], response(204, "", "")),
        ]);
        let client = Connection::new(&config(url)).unwrap();
        let remote = client.get().unwrap().unwrap();
        assert_eq!(remote.etag.as_deref(), Some("\"version1\""));
        client.put(&remote.data, Some(&remote), false).unwrap();
        worker.join().unwrap();
    }
    #[test]
    fn concurrent_remote_update_is_reported_instead_of_overwritten() {
        let (url, worker) = server(vec![(
            "PUT",
            vec!["if-none-match: *"],
            response(412, "", ""),
        )]);
        let client = Connection::new(&config(url)).unwrap();
        assert!(client
            .put(&AppData::seed(), None, false)
            .unwrap_err()
            .contains("另一设备"));
        worker.join().unwrap();
    }
    #[test]
    fn weak_etag_blocks_merge_but_explicit_overwrite_is_supported() {
        let (url, worker) = server(vec![
            ("GET", vec![], response(200, "ETag: W/\"v1\"\r\n", &json())),
            ("PUT", vec!["if-match: *"], response(204, "", "")),
        ]);
        let client = Connection::new(&config(url)).unwrap();
        let remote = client.get().unwrap().unwrap();
        assert!(remote.etag.is_none());
        assert!(client
            .put(&remote.data, Some(&remote), false)
            .unwrap_err()
            .contains("ETag"));
        client.put(&remote.data, Some(&remote), true).unwrap();
        worker.join().unwrap();
    }
    #[test]
    fn asynchronous_put_acceptance_is_not_reported_as_completed() {
        let (url, worker) = server(vec![("PUT", vec![], response(202, "", ""))]);
        let client = Connection::new(&config(url)).unwrap();
        assert!(client
            .put(&AppData::seed(), None, false)
            .unwrap_err()
            .contains("未确认"));
        worker.join().unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn basic_auth_uses_the_decrypted_password() {
        let (url, worker) = server(vec![(
            "GET",
            vec!["authorization: basic zml4dhvyzs11c2vyomzpehr1cmutcgfzcw=="],
            response(404, "", ""),
        )]);
        let mut settings = config(url);
        settings.sealed_password = seal(b"fixture-pass").unwrap();
        assert!(Connection::new(&settings).unwrap().get().unwrap().is_none());
        worker.join().unwrap();
    }
    #[test]
    fn authentication_and_redirect_errors_are_not_followed() {
        for (status, expected) in [
            (401, "认证"),
            (403, "认证"),
            (302, "重定向"),
            (409, "父目录"),
        ] {
            let (url, worker) = server(vec![(
                "GET",
                vec![],
                response(status, "Location: https://example.com/elsewhere\r\n", ""),
            )]);
            let client = Connection::new(&config(url)).unwrap();
            assert!(client.get().err().unwrap().contains(expected));
            worker.join().unwrap();
        }
    }
    #[test]
    fn oversized_and_malformed_remote_files_are_rejected() {
        let (url, worker) = server(vec![(
            "GET",
            vec![],
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                LIMIT + 1
            ),
        )]);
        assert!(Connection::new(&config(url))
            .unwrap()
            .get()
            .err()
            .unwrap()
            .contains("10 MB"));
        worker.join().unwrap();
        let (url, worker) = server(vec![("GET", vec![], response(200, "", "not json"))]);
        assert!(Connection::new(&config(url)).unwrap().get().is_err());
        worker.join().unwrap();
    }
    #[cfg(windows)]
    #[test]
    fn password_is_encrypted_kept_or_cleared_without_exporting_it() {
        let directory = std::env::current_dir()
            .unwrap()
            .join(".test-data")
            .join(format!("webdav-config-{}", data::now()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("webdav.json");
        let url = "https://example.com/config.json".to_string();
        let public = save(
            &path,
            ConfigInput {
                url: url.clone(),
                username: "test".into(),
                password: Some("fixture-password".into()),
            },
        )
        .unwrap();
        assert!(public.has_password);
        assert!(!String::from_utf8(std::fs::read(&path).unwrap())
            .unwrap()
            .contains("fixture-password"));
        assert_eq!(load(&path).unwrap().password().unwrap(), "fixture-password");
        assert!(!serde_json::to_string(&public)
            .unwrap()
            .contains("sealedPassword"));
        save(
            &path,
            ConfigInput {
                url: url.clone(),
                username: "test".into(),
                password: None,
            },
        )
        .unwrap();
        assert_eq!(load(&path).unwrap().password().unwrap(), "fixture-password");
        assert!(save(
            &path,
            ConfigInput {
                url: "https://other.example/config.json".into(),
                username: "test".into(),
                password: None
            }
        )
        .is_err());
        save(
            &path,
            ConfigInput {
                url,
                username: "test".into(),
                password: Some(String::new()),
            },
        )
        .unwrap();
        assert!(!load(&path).unwrap().public().has_password);
    }
    #[test]
    fn merging_remote_keeps_local_preferences_and_newer_edits() {
        let mut local = AppData::seed();
        let mut remote = local.clone();
        local.settings.theme = data::Theme::Dark;
        local.prompts[0].updated_at = 50;
        local.prompts[0].content = "newer local edit".into();
        remote.prompts[0].updated_at = 1;
        remote.categories.push("remote empty category".into());
        local
            .apply(data::Mutation::Import {
                data: remote,
                mode: "merge".into(),
            })
            .unwrap();
        assert_eq!(local.settings.theme, data::Theme::Dark);
        assert_eq!(local.prompts[0].content, "newer local edit");
        assert!(local.categories.contains(&"remote empty category".into()));
    }
}
