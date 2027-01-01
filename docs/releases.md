# Windows releases

Manager and Proxy have independent versions and Windows builds. Update `CMakeLists.txt` for Proxy or `manager/Cargo.toml` and `manager/Cargo.lock` for Manager.

## Offline bundle

Set `packaging/bundled-proxy-tag.txt` to an exact release tag such as `proxy-v0.7.0`. Manager CI verifies the manual ZIP against its GitHub SHA-256 digest. The pinned release may be a pre-release.

If the release does not exist yet, Manager CI builds the proxy from the same commit only when its version matches the pin. This bundle is marked Pre-release.

## Publishing

1. Run **Windows Proxy CI** or **Windows Manager CI** on `main`. Test the ZIP from the successful run and retain its run ID.
2. On `main`, open **Actions → Publish existing component build → Run workflow**. Select the component and enter its run ID and numeric version, for example `0.7.0`.
3. Leave **Mark as pre-release** enabled for beta builds. Clear it for stable releases.

Publish Proxy first in a new repository. The workflow verifies the artifact and creates `proxy-vX.Y.Z` or `manager-vX.Y.Z`. It refuses to overwrite an existing release.
