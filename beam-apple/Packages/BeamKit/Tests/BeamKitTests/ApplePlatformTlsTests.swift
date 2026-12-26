import Foundation
import Security
import Testing

@testable import BeamFFI

/// Which servers the device vouches for, beyond the public roots the core has.
///
/// Over real certificates and the real trust evaluation. The authority is
/// handed to the one trust being judged, because installing it would change the
/// machine the tests run on.
@Suite("Apple platform TLS")
struct ApplePlatformTlsTests {
    /// A private authority, DER, base64. Valid from 2026-12-01 to 2036-12-01.
    ///
    /// Regenerate with:
    ///
    ///     openssl ecparam -name prime256v1 -genkey -noout -out ca.key
    ///     openssl req -x509 -new -key ca.key -sha256 \
    ///         -not_before 20261201000000Z -not_after 20361201000000Z \
    ///         -subj "/CN=Beam test authority" \
    ///         -addext "basicConstraints=critical,CA:TRUE" \
    ///         -addext "keyUsage=critical,keyCertSign,cRLSign" -out ca.pem
    ///     openssl x509 -in ca.pem -outform DER | base64
    private static let authority =
        "MIIBfzCCASagAwIBAgIUMt0nFo5FlyftdYM6lIUT7EUfkGswCgYIKoZIzj0EAwIwHjEcMBoGA1UEAwwTQmVhbSB0ZXN0IGF1dGhvcml0eTAeFw0yNjEyMDEwMDAwMDBaFw0zNjEyMDEwMDAwMDBaMB4xHDAaBgNVBAMME0JlYW0gdGVzdCBhdXRob3JpdHkwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAATSOauNjw/Bj4okhWZtWslDM5d8I7zSoCwh2k14KNerfqqhMGJI88QjEHyJrx86zK2HwjoZ5NXuQ8USM82bYaC4o0IwQDAdBgNVHQ4EFgQUIykGb7vpSutECogixJ4wfCfNpi4wDwYDVR0TAQH/BAUwAwEB/zAOBgNVHQ8BAf8EBAMCAQYwCgYIKoZIzj0EAwIDRwAwRAIgEDJkd4KyBWDZfqgg/77sHwRizhyg37mGDPhjacA8JhwCIE/RUt66EyK4aIXJTZf5rqg3huUppxzOUctS+m0GJG35"

    /// A certificate it issued for `beam.invalid`, for the year from 2026-12-01.
    ///
    /// Regenerate with:
    ///
    ///     openssl ecparam -name prime256v1 -genkey -noout -out leaf.key
    ///     openssl req -x509 -new -key leaf.key -CA ca.pem -CAkey ca.key \
    ///         -sha256 -not_before 20261201000000Z -not_after 20271201000000Z \
    ///         -subj "/CN=beam.invalid" \
    ///         -addext "basicConstraints=critical,CA:FALSE" \
    ///         -addext "keyUsage=critical,digitalSignature" \
    ///         -addext "extendedKeyUsage=serverAuth" \
    ///         -addext "subjectAltName=DNS:beam.invalid" -out leaf.pem
    ///     openssl x509 -in leaf.pem -outform DER | base64
    private static let server =
        "MIIBxjCCAW2gAwIBAgIULIezeSEpVn/4CMEH1Q3+rfMZfnAwCgYIKoZIzj0EAwIwHjEcMBoGA1UEAwwTQmVhbSB0ZXN0IGF1dGhvcml0eTAeFw0yNjEyMDEwMDAwMDBaFw0yNzEyMDEwMDAwMDBaMBcxFTATBgNVBAMMDGJlYW0uaW52YWxpZDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABHw1XTLqq9Een/zsuvtJ9cUHwzqdkC9wwlG/2G1KBmeLZvEF8xUkKKTjw8qp6lSv07nbV40ifF4/rzbe5SeYzrSjgY8wgYwwHQYDVR0OBBYEFKjxSCAAZYvOacEmE6vE/Kd28Zo/MB8GA1UdIwQYMBaAFCMpBm+76UrrRAqIIsSeMHwnzaYuMAwGA1UdEwEB/wQCMAAwDgYDVR0PAQH/BAQDAgeAMBMGA1UdJQQMMAoGCCsGAQUFBwMBMBcGA1UdEQQQMA6CDGJlYW0uaW52YWxpZDAKBggqhkjOPQQDAgNHADBEAiAJM/mVQDYy7CmNapCeqlmGnKMtu07A76wVmK8gtTACPQIgNH6U4wH1IbnE+wILoxOkU/9Ej387REQCTLfKD/mM9mQ="

    /// 2027-01-15, while both certificates are valid.
    private static let whileValid = Date(timeIntervalSince1970: 1_800_000_000)
    /// 2028-01-10, after the server's has expired.
    private static let afterExpiry = Date(timeIntervalSince1970: 1_831_100_000)

    private static func der(_ base64: String) throws -> Data {
        try #require(Data(base64Encoded: base64))
    }

    /// A device on which the authority is, or is not, installed.
    private static func device(
        trustingAuthority: Bool,
        on date: Date = whileValid
    ) throws -> ApplePlatformTls {
        let installed = try der(authority)
        return ApplePlatformTls { trust in
            SecTrustSetVerifyDate(trust, date as CFDate)
            guard trustingAuthority,
                let anchor = SecCertificateCreateWithData(nil, installed as CFData)
            else { return }
            SecTrustSetAnchorCertificates(trust, [anchor] as CFArray)
        }
    }

    private static func isUntrusted(_ error: any Error) -> Bool {
        guard case PlatformTlsError.Untrusted = error else { return false }
        return true
    }

    @Test("a server whose authority is installed is vouched for")
    func installedAuthorityIsTrusted() throws {
        let device = try Self.device(trustingAuthority: true)

        try device.verifyServer(chain: [Self.der(Self.server)], host: "beam.invalid")
    }

    @Test("a server whose authority is not installed is not")
    func unknownAuthorityIsRefused() throws {
        let device = try Self.device(trustingAuthority: false)
        let chain = [try Self.der(Self.server), try Self.der(Self.authority)]

        // Presenting the authority must not be enough to make it trusted.
        #expect {
            try device.verifyServer(chain: chain, host: "beam.invalid")
        } throws: {
            Self.isUntrusted($0)
        }
    }

    @Test("an installed authority vouches for no other host, and for nothing expired")
    func hostAndDateAreChecked() throws {
        let chain = [try Self.der(Self.server)]
        let device = try Self.device(trustingAuthority: true)
        let later = try Self.device(trustingAuthority: true, on: Self.afterExpiry)

        #expect {
            try device.verifyServer(chain: chain, host: "elsewhere.invalid")
        } throws: {
            Self.isUntrusted($0)
        }
        #expect {
            try later.verifyServer(chain: chain, host: "beam.invalid")
        } throws: {
            Self.isUntrusted($0)
        }
    }

    @Test("a chain with a certificate that cannot be read is refused")
    func unreadableChainIsRefused() throws {
        let device = try Self.device(trustingAuthority: true)
        let chain = [try Self.der(Self.server), Data("not a certificate".utf8)]

        #expect {
            try device.verifyServer(chain: chain, host: "beam.invalid")
        } throws: {
            Self.isUntrusted($0)
        }
    }
}
