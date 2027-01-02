# Changelog

## [0.12.0](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.11.1...v0.12.0) (2027-01-02)


### ⚠ BREAKING CHANGES

* Load environments on first request and remove proxy_key ([#80](https://github.com/Flagsmith/edge-proxy-rs/issues/80))

### Features

* Load environments on first request and remove proxy_key ([#80](https://github.com/Flagsmith/edge-proxy-rs/issues/80)) ([3c7f07a](https://github.com/Flagsmith/edge-proxy-rs/commit/3c7f07ae40168c351d9b65e9eb07a3281f3737e2))


### Bug Fixes

* **edge-proxy:** bump the Rust flag engine to 0.7.3 ([#77](https://github.com/Flagsmith/edge-proxy-rs/issues/77)) ([dd34b87](https://github.com/Flagsmith/edge-proxy-rs/commit/dd34b8711a93f0168272a2257d792bb448bb2265))


### CI

* Let Renovate bump flagsmith-flag-engine ([#78](https://github.com/Flagsmith/edge-proxy-rs/issues/78)) ([36a77b6](https://github.com/Flagsmith/edge-proxy-rs/commit/36a77b6b12da88411396742c00f843dd34168b65))

## [0.11.1](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.11.0...v0.11.1) (2026-12-31)


### Bug Fixes

* **Edge Proxy:** Honor hide disabled flags ([#74](https://github.com/Flagsmith/edge-proxy-rs/issues/74)) ([5ddbfae](https://github.com/Flagsmith/edge-proxy-rs/commit/5ddbfaed89cb5508a86fedc45915edd200bb709f))
* **Edge:** Edge Server returns traits when "hide sensitive data" is on ([#75](https://github.com/Flagsmith/edge-proxy-rs/issues/75)) ([910c643](https://github.com/Flagsmith/edge-proxy-rs/commit/910c6430fe417680bcf50ec54616dee5f59f4c09))

## [0.11.0](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.10.1...v0.11.0) (2026-12-30)


### Features

* **edge-proxy-rs:** add a hook for where environment documents come from ([#73](https://github.com/Flagsmith/edge-proxy-rs/issues/73)) ([f44415b](https://github.com/Flagsmith/edge-proxy-rs/commit/f44415b179ade72729cc11b8d7fb10167525afa2))


### Dependency Updates

* **Security:** Update the TLS stack to clear eight advisories ([#71](https://github.com/Flagsmith/edge-proxy-rs/issues/71)) ([148f168](https://github.com/Flagsmith/edge-proxy-rs/commit/148f1689c2f94097eda26477f76449ccecbe9c9e))

## [0.10.1](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.10.0...v0.10.1) (2026-12-18)


### Bug Fixes

* **edge-proxy:** bump the Rust flag engine to 0.7.2 ([#68](https://github.com/Flagsmith/edge-proxy-rs/issues/68)) ([84da250](https://github.com/Flagsmith/edge-proxy-rs/commit/84da25078a82db389a990d71387765770a9b9956))

## [0.10.0](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.9.0...v0.10.0) (2026-12-18)


### ⚠ BREAKING CHANGES

* `IdentityTraits` has a new `hash_key` field.

### Features

* Add an identity tracker hook ([#64](https://github.com/Flagsmith/edge-proxy-rs/issues/64)) ([638853c](https://github.com/Flagsmith/edge-proxy-rs/commit/638853c6f66b84e37ebcf36eaa2817c561b82dca))
* let the identity store choose the identity hash key ([#66](https://github.com/Flagsmith/edge-proxy-rs/issues/66)) ([f2517f7](https://github.com/Flagsmith/edge-proxy-rs/commit/f2517f7fca5ba092b1431f58497bfce6111afb5e))


### Dependency Updates

* Update base images from bookworm (12) to trixie (13) ([#67](https://github.com/Flagsmith/edge-proxy-rs/issues/67)) ([170f74d](https://github.com/Flagsmith/edge-proxy-rs/commit/170f74d289fa89c893034adf8bcdbdd3b69522ca))

## [0.9.0](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.8.0...v0.9.0) (2026-12-17)


### ⚠ BREAKING CHANGES

* the proxy no longer reports usage itself, and the usage_flush_interval_seconds setting is gone. Install a tracker with Server::usage_tracker to count served requests.

### Features

* replace built-in usage reporting with a usage tracker hook ([#62](https://github.com/Flagsmith/edge-proxy-rs/issues/62)) ([a199a63](https://github.com/Flagsmith/edge-proxy-rs/commit/a199a63e5f8a89725a494a604038bbeaa85e20a9))

## [0.8.0](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.7.0...v0.8.0) (2026-12-16)


### ⚠ BREAKING CHANGES

* Replace the built-in proxy config fetch with an environment source hook ([#55](https://github.com/Flagsmith/edge-proxy-rs/issues/55))

### Features

* Replace the built-in proxy config fetch with an environment source hook ([#55](https://github.com/Flagsmith/edge-proxy-rs/issues/55)) ([627dbb1](https://github.com/Flagsmith/edge-proxy-rs/commit/627dbb15c27e146673a92e626db67956490d1d33))

## [0.7.0](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.6.1...v0.7.0) (2026-12-15)


### ⚠ BREAKING CHANGES

* with proxy_key set, the Flagsmith API must serve /api/v1/proxy/environment-document/.

### Features

* Fetch environment documents with the proxy key ([#58](https://github.com/Flagsmith/edge-proxy-rs/issues/58)) ([b977791](https://github.com/Flagsmith/edge-proxy-rs/commit/b977791db7851ee88d9322e619555d699e22bf66))

## [0.6.1](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.6.0...v0.6.1) (2026-12-14)


### Bug Fixes

* log the underlying cause of failed HTTP requests ([#56](https://github.com/Flagsmith/edge-proxy-rs/issues/56)) ([8b8a56b](https://github.com/Flagsmith/edge-proxy-rs/commit/8b8a56bcb2cf4b10d1f40059b2efa9fd9193a093))

## [0.6.0](https://github.com/Flagsmith/edge-proxy-rs/compare/v0.5.0...v0.6.0) (2026-12-11)


### ⚠ BREAKING CHANGES

* callers of run() must call setup_logging themselves, or nothing is logged. setup_logging takes a second argument.
* IdentityStore now has a single sync_traits method that takes the environment key type and returns the identity's traits.

### Features

* expose the config loader to applications built on the crate ([#49](https://github.com/Flagsmith/edge-proxy-rs/issues/49)) ([c4005b6](https://github.com/Flagsmith/edge-proxy-rs/commit/c4005b60575f78004adce6e90a3092878f5ebee5))
* let applications built on the crate add a log layer ([#52](https://github.com/Flagsmith/edge-proxy-rs/issues/52)) ([5f3cdd6](https://github.com/Flagsmith/edge-proxy-rs/commit/5f3cdd68b03a41d8b04ad4f2a537ae7ea1038c0d))
* replace load_traits and save_traits with sync_traits ([#48](https://github.com/Flagsmith/edge-proxy-rs/issues/48)) ([28a2974](https://github.com/Flagsmith/edge-proxy-rs/commit/28a29740645643c0f05258beacc76ae48b07ccf3))


### Bug Fixes

* authenticate every server-side key sharing a client-side key ([#53](https://github.com/Flagsmith/edge-proxy-rs/issues/53)) ([ea57fd0](https://github.com/Flagsmith/edge-proxy-rs/commit/ea57fd0a2b0d5d5e220e72272ab4be3591d974aa))


### CI

* bump minor for breaking changes before 1.0 ([#54](https://github.com/Flagsmith/edge-proxy-rs/issues/54)) ([47d4672](https://github.com/Flagsmith/edge-proxy-rs/commit/47d467266ffcfa10b7980f01e159644aeba36bd5))


### Dependency Updates

* Update Rust crate serde_json to v1.0.157 [SECURITY] ([#50](https://github.com/Flagsmith/edge-proxy-rs/issues/50)) ([b771e64](https://github.com/Flagsmith/edge-proxy-rs/commit/b771e640aef9e58baf98978d41aeb4571785f137))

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
