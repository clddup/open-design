// The settings file contains only a keychain locator or a user-bound DPAPI blob.
use super::*;

fn scope(root: &Path, info: &Service) -> String {
    let mut data = root.as_os_str().as_encoded_bytes().to_vec();
    data.extend_from_slice(info.id.as_bytes());
    data.extend_from_slice(info.provider.name().as_bytes());
    data.extend_from_slice(info.endpoint.as_bytes());
    storage::digest(&data)
}

pub(super) fn save(root: &Path, info: &Service, key: &str) -> Result<String> {
    platform::save(&scope(root, info), key).context("无法安全保存 API Key")
}

pub(super) fn load(root: &Path, info: &Service, token: &str) -> Result<String> {
    ensure!(token.len() <= 32768, "凭据引用无效");
    platform::load(&scope(root, info), token).context("无法读取 API Key")
}

pub(super) fn remove(root: &Path, info: &Service, token: &str) -> Result<()> {
    platform::remove(&scope(root, info), token).context("未能清除旧凭据")
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };

    const SERVICE: &str = "OpenDesign · Model API";

    pub(super) fn save(scope: &str, key: &str) -> Result<String> {
        let id = Uuid::new_v4();
        set_generic_password(SERVICE, &format!("{scope}:{id}"), key.as_bytes())?;
        Ok(id.to_string())
    }

    pub(super) fn load(scope: &str, token: &str) -> Result<String> {
        let account = format!("{scope}:{}", Uuid::parse_str(token)?);
        Ok(String::from_utf8(get_generic_password(SERVICE, &account)?)?)
    }

    pub(super) fn remove(scope: &str, token: &str) -> Result<()> {
        let account = format!("{scope}:{}", Uuid::parse_str(token)?);
        match delete_generic_password(SERVICE, &account) {
            Err(e) if e.code() != -25300 => Err(e.into()), // errSecItemNotFound
            _ => Ok(()),
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };

    fn protect(scope: &str, bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
        let blob = |data: &[u8]| CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr().cast_mut(),
        };
        let data = blob(bytes);
        let entropy = blob(scope.as_bytes());
        let mut result = CRYPT_INTEGER_BLOB::default();
        let flags = CRYPTPROTECT_UI_FORBIDDEN;
        // Input buffers remain live and read-only. DPAPI allocates the result with LocalAlloc.
        unsafe {
            let ok = if encrypt {
                CryptProtectData(&data, null(), &entropy, null(), null(), flags, &mut result)
            } else {
                CryptUnprotectData(
                    &data,
                    null_mut(),
                    &entropy,
                    null(),
                    null(),
                    flags,
                    &mut result,
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            ensure!(!result.pbData.is_null(), "凭据为空");
            let output = std::slice::from_raw_parts_mut(result.pbData, result.cbData as usize);
            let value = output.to_vec();
            output.fill(0);
            LocalFree(result.pbData.cast());
            Ok(value)
        }
    }

    pub(super) fn save(scope: &str, key: &str) -> Result<String> {
        Ok(STANDARD.encode(protect(scope, key.as_bytes(), true)?))
    }

    pub(super) fn load(scope: &str, token: &str) -> Result<String> {
        Ok(String::from_utf8(protect(
            scope,
            &STANDARD.decode(token)?,
            false,
        )?)?)
    }

    pub(super) fn remove(_: &str, _: &str) -> Result<()> {
        // No separate vault entry: atomically replacing the settings file removes the blob.
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use super::*;

    pub(super) fn save(_: &str, _: &str) -> Result<String> {
        anyhow::bail!("此平台暂不支持安全凭据存储")
    }
    pub(super) use save as load;
    pub(super) fn remove(_: &str, _: &str) -> Result<()> {
        anyhow::bail!("不支持的凭据类型")
    }
}
