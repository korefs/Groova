import Foundation
import Security

// This is an app-to-app pairing key, not an account credential. The matching
// installation marker is stored in the library; a reinstall cannot reuse it.
enum Pairing {
    static func command(_ action: String, _ value: String) -> String? {
        let query = [kSecClass: kSecClassGenericPassword,
                     kSecAttrService: "cc.groova.mobile.local-transfer",
                     kSecAttrAccount: "desktop"] as [String: Any]
        switch action {
        case "get":
            var lookup = query
            lookup[kSecReturnData as String] = true
            var result: CFTypeRef?
            guard SecItemCopyMatching(lookup as CFDictionary, &result) == errSecSuccess,
                  let bytes = result as? Data else { return nil }
            return String(data: bytes, encoding: .utf8)
        case "save":
            guard value.utf8.count == 44 else { return nil }
            let fields = [kSecValueData: Data(value.utf8),
                          kSecAttrAccessible: kSecAttrAccessibleWhenUnlockedThisDeviceOnly] as [String: Any]
            let status = SecItemUpdate(query as CFDictionary, fields as CFDictionary)
            if status == errSecItemNotFound {
                let item = query.merging(fields) { _, field in field }
                return SecItemAdd(item as CFDictionary, nil) == errSecSuccess ? "ok" : nil
            }
            return status == errSecSuccess ? "ok" : nil
        case "forget":
            let status = SecItemDelete(query as CFDictionary)
            return status == errSecSuccess || status == errSecItemNotFound ? "ok" : nil
        default: return nil
        }
    }
}
