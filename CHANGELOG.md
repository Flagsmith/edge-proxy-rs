# Changelog

## [0.5.0](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.4.0...v0.5.0) (2026-12-04)


### Features

* Report served-request usage ([#19](https://github.com/Flagsmith/edge-proxy-rs/issues/19)) ([7183836](https://github.com/Flagsmith/edge-proxy-rs/commit/7183836f3e65488fd363daac02d791b18a2bc86d))
* validate identity trait limits ([#33](https://github.com/Flagsmith/edge-proxy-rs/issues/33)) ([44922d4](https://github.com/Flagsmith/edge-proxy-rs/commit/44922d46ae4714e1afe8e18e12dfd9e1c8f0fce1))


### CI

* Add explicit read-only GITHUB_TOKEN permissions to workflows ([#46](https://github.com/Flagsmith/edge-proxy-rs/issues/46)) ([dd6e266](https://github.com/Flagsmith/edge-proxy-rs/commit/dd6e266d58af83d026eafdf26298e2ca38128020))
* Log in to Docker Hub with OIDC instead of a stored token ([#47](https://github.com/Flagsmith/edge-proxy-rs/issues/47)) ([83e3907](https://github.com/Flagsmith/edge-proxy-rs/commit/83e390778cc7bc955c8dccba2f0fb8370a6b386a))
* Pin GitHub Actions to commit SHAs ([#45](https://github.com/Flagsmith/edge-proxy-rs/issues/45)) ([8bf4b56](https://github.com/Flagsmith/edge-proxy-rs/commit/8bf4b56ca8726e756b51537d216803e761c61096))


### Dependency Updates

* Update Rust crate anyhow to v1.0.103 [SECURITY] ([#42](https://github.com/Flagsmith/edge-proxy-rs/issues/42)) ([b906670](https://github.com/Flagsmith/edge-proxy-rs/commit/b906670f28688c5af36eecdb6faf7463b1d70bd4))
* Update Rust crate tokio to v1.51.6 [SECURITY] ([#43](https://github.com/Flagsmith/edge-proxy-rs/issues/43)) ([5abc2e1](https://github.com/Flagsmith/edge-proxy-rs/commit/5abc2e132b395f005b10a5fd68204f4f23dda96b))


### Other

* add Renovate with the shared preset ([#39](https://github.com/Flagsmith/edge-proxy-rs/issues/39)) ([cc000a9](https://github.com/Flagsmith/edge-proxy-rs/commit/cc000a9657bc30ab5b417b349e30c0d5936d2df2))

## [0.4.0](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.3.0...v0.4.0) (2026-11-28)


### Features

* read settings from environment variables ([#27](https://github.com/Flagsmith/edge-proxy-rs/issues/27)) ([d4c4ef7](https://github.com/Flagsmith/edge-proxy-rs/commit/d4c4ef756a0b44ed4711739b8fc7553d0f1c516c))
* Send Flagsmith-identifying User-Agent to the Flagsmith API ([#36](https://github.com/Flagsmith/edge-proxy-rs/issues/36)) ([2bc8fa3](https://github.com/Flagsmith/edge-proxy-rs/commit/2bc8fa3a3ae09067f002344dfe71cd7ae21f30ac))


### Bug Fixes

* treat null trait values as unset in evaluation ([#38](https://github.com/Flagsmith/edge-proxy-rs/issues/38)) ([69729f9](https://github.com/Flagsmith/edge-proxy-rs/commit/69729f96fa377ae80a8e810eb6c99c0843881894))


### CI

* Automate releases ([#35](https://github.com/Flagsmith/edge-proxy-rs/issues/35)) ([f5a5b3d](https://github.com/Flagsmith/edge-proxy-rs/commit/f5a5b3d90df88b6c26efa1bcaab1b8ca6b8477d5))


### Refactoring

* move server startup into the library ([#32](https://github.com/Flagsmith/edge-proxy-rs/issues/32)) ([4f1b67b](https://github.com/Flagsmith/edge-proxy-rs/commit/4f1b67b2123df3df970172679ac93c3bdffe7121))
