# WebAuthn test fixtures

Read by `../tests.rs` with `include_str!`/`include_bytes!`, and by `crates/hub-core/tests/passkey.rs`.
None of this is built into the core.

## `test_only_rsa_2048.pk8`

A 2048-bit RSA private key made for these tests only, on 2026-12-13, and used for nothing
else (it signs the RS256 assertions of the software authenticator in the tests). Made with
OpenSSL 3.5.5:

```
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -outform DER -out test_rsa_2048.der
openssl pkcs8 -topk8 -nocrypt -inform DER -outform DER -in test_rsa_2048.der -out test_rsa_2048.pk8
```

The first step writes PKCS#1; the second converts it to the PKCS#8 that
`ring::signature::RsaKeyPair::from_pkcs8` reads. Only the PKCS#8 file is kept.

## Samples of real authenticators

Responses recorded from real authenticators, copied from the tests of public WebAuthn
libraries. The binary fields were re-encoded as base64url without padding (the bytes are
unchanged); `challenge`, `origin` and `rpId` are the ones those tests check them with. Each file
also names its source, license and authenticator.

| File | Authenticator | Source |
| :--- | :--- | :--- |
| `windows-hello-registration.json` | Windows Hello (TPM attestation), RS256, UV=1 | Yubico java-webauthn-server `RealExamples.WindowsHelloTpm` |
| `apple-registration.json`, `apple-authentication.json` | Apple iOS (apple attestation), ES256, UV=1; one credential, registered then used | Yubico java-webauthn-server `RealExamples.AppleAttestationIos` |
| `android-registration.json` | Android, Pixel (android-key attestation), ES256, UV=1 | py_webauthn `test_verify_attestation_android_key_root_5` |
| `rs256-authentication.json` | not named by its source: an RS256 credential, UV=1 | py_webauthn `test_verify_authentication_response_with_RSA_public_key` |
| `yubikey5-registration.json`, `yubikey5-authentication.json` | YubiKey 5 security key, ES256, UV=0 (must be refused) | Yubico java-webauthn-server `RealExamples.YubiKey5` |

No public sample was found of a Windows Hello assertion or an Android assertion named as
such; `rs256-authentication.json` stands for an RS256 assertion.

Sources, at these commits:

- Yubico java-webauthn-server, `webauthn-server-core/src/test/scala/com/yubico/webauthn/test/RealExamples.scala`,
  https://github.com/Yubico/java-webauthn-server/blob/3a7edfb2609696808e8daad2508115bd43d88d3f/webauthn-server-core/src/test/scala/com/yubico/webauthn/test/RealExamples.scala
  (BSD-2-Clause, license below)
- py_webauthn (Duo Labs), `tests/`,
  https://github.com/duo-labs/py_webauthn/tree/e2c5c26a61c2dbf9fb526c8a84596768826c0aee/tests
  (BSD-3-Clause, license below)

### Yubico java-webauthn-server license (BSD-2-Clause)

```
Copyright (c) 2014-2018, Yubico AB
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this
   list of conditions and the following disclaimer.

2. Redistributions in binary form must reproduce the above copyright notice,
   this list of conditions and the following disclaimer in the documentation
   and/or other materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

### py_webauthn license (BSD-3-Clause)

```
Copyright (c) 2017-2021 Duo Security, Inc. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

1. Redistributions of source code must retain the above copyright
   notice, this list of conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright
   notice, this list of conditions and the following disclaimer in the
   documentation and/or other materials provided with the distribution.
3. Neither the name of the copyright holder nor the names of its
   contributors may be used to endorse or promote products derived from
   this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS
IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO,
THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR
PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR
CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```
