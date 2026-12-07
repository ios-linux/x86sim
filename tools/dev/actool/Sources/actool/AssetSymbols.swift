import Foundation

/// Generated asset symbols (ColorResource / ImageResource), in the text actool 27.0 writes.
enum AssetSymbols {
    struct Asset {
        var name: String
        var relativePath: String
        var isColor: Bool
        var catalogPath: String
    }

    static func collect(catalog: URL) throws -> [Asset] {
        var found: [Asset] = []
        func walk(_ dir: URL, prefix: String, relative: String) throws {
            let children = try FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
            for child in children.sorted(by: { $0.lastPathComponent < $1.lastPathComponent }) {
                let base = child.deletingPathExtension().lastPathComponent
                let rel = "\(relative)/\(child.lastPathComponent)"
                switch child.pathExtension {
                case "colorset":
                    found.append(Asset(name: prefix + base, relativePath: rel, isColor: true, catalogPath: catalog.path))
                case "imageset":
                    found.append(Asset(name: prefix + base, relativePath: rel, isColor: false, catalogPath: catalog.path))
                case "":
                    guard child.hasDirectoryPath || (try? child.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true
                    else { continue }
                    try walk(child, prefix: prefix + (providesNamespace(child) ? base + "/" : ""), relative: rel)
                default: continue
                }
            }
        }
        try walk(catalog, prefix: "", relative: ".")
        return found
    }

    static func providesNamespace(_ folder: URL) -> Bool {
        guard let data = try? Data(contentsOf: folder.appendingPathComponent("Contents.json")),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let properties = json["properties"] as? [String: Any] else { return false }
        return properties["provides-namespace"] as? Bool ?? false
    }

    static func words(_ name: String) -> [String] {
        name.split(whereSeparator: { !$0.isLetter && !$0.isNumber }).map(String.init)
    }

    private static let swiftKeywords: Set<String> = [
        // Declarations
        "associatedtype", "class", "deinit", "enum", "extension", "fileprivate", "func", "import",
        "init", "inout", "internal", "let", "open", "operator", "private", "precedencegroup",
        "protocol", "public", "rethrows", "static", "struct", "subscript", "typealias", "var",
        // Statements
        "break", "case", "catch", "continue", "default", "defer", "do", "else", "fallthrough",
        "for", "guard", "if", "in", "repeat", "return", "switch", "throw", "where", "while",
        // Expressions & types
        "Any", "as", "await", "false", "is", "nil", "self", "Self", "super", "throws", "true", "try",
    ]

    /// "Dot" -> "dot", "brand-blue" -> "brandBlue", "URL" -> "url".
    static func swiftName(_ name: String) -> String {
        let parts = words(name)
        guard let first = parts.first else { return "_" }
        let head = first == first.uppercased() ? first.lowercased() : first.prefix(1).lowercased() + first.dropFirst()
        let name = head + parts.dropFirst().map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined()
        return name.first?.isNumber == true ? "_" + name : name
    }

    static func escapedSwiftName(_ name: String) -> String {
        let ident = swiftName(name)
        return swiftKeywords.contains(ident) ? "`\(ident)`" : ident
    }

    /// "Dot" -> "Dot", "brand-blue" -> "BrandBlue".
    static func objcName(_ name: String) -> String {
        words(name).map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined()
    }

    private static func uniqueBySwiftName(_ assets: [Asset]) -> [Asset] {
        var seen: Set<String> = []
        return assets.filter { seen.insert(swiftName($0.name)).inserted }
    }

    private static func escapeLiteral(_ s: String) -> String {
        s.replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"")
    }

    static func swift(_ assets: [Asset], generateExtensions: Bool = false) -> String {
        var out = """
        import Foundation
        #if canImport(DeveloperToolsSupport)
        import DeveloperToolsSupport
        #endif

        """
        if generateExtensions {
            out += """
            #if canImport(AppKit)
            import AppKit
            #endif
            #if canImport(UIKit)
            import UIKit
            #endif
            #if canImport(SwiftUI)
            import SwiftUI
            #endif

            """
        }
        out += """

        #if SWIFT_PACKAGE
        private let resourceBundle = Foundation.Bundle.module
        #else
        private class ResourceBundleClass {}
        private let resourceBundle = Foundation.Bundle(for: ResourceBundleClass.self)
        #endif


        """
        let colors = uniqueBySwiftName(assets.filter(\.isColor))
        let images = uniqueBySwiftName(assets.filter { !$0.isColor })

        for (group, isColor, kind, mark) in [(colors, true, "ColorResource", "Color"), (images, false, "ImageResource", "Image")] {
            guard !group.isEmpty else { continue }
            out += "// MARK: - \(mark) Symbols -\n\n"
            out += "@available(iOS 17.0, macOS 14.0, tvOS 17.0, watchOS 10.0, *)\n"
            out += "extension DeveloperToolsSupport.\(kind) {\n\n"
            for asset in group {
                let what = isColor ? "color" : "image"
                let lit = escapeLiteral(asset.name)
                out += "    /// The \"\(lit)\" asset catalog \(what) resource.\n"
                out += "    static let \(escapedSwiftName(asset.name)) = DeveloperToolsSupport.\(kind)"
                out += "(name: \"\(lit)\", bundle: resourceBundle)\n\n"
            }
            out += "}\n\n"
        }

        if generateExtensions {
            if !colors.isEmpty {
                out += "// MARK: - Color Extensions -\n\n"
                out += "#if canImport(AppKit) && !targetEnvironment(macCatalyst)\n"
                out += "@available(macOS 10.13, *)\n"
                out += "extension AppKit.NSColor {\n\n"
                for asset in colors {
                    let lit = escapeLiteral(asset.name)
                    out += "    /// The \"\(lit)\" asset catalog color.\n"
                    out += "    static var \(escapedSwiftName(asset.name)): AppKit.NSColor {\n"
                    out += "        AppKit.NSColor(named: \"\(lit)\", bundle: resourceBundle)!\n"
                    out += "    }\n\n"
                }
                out += "}\n#endif\n\n"

                out += "#if canImport(UIKit) && !os(watchOS)\n"
                out += "@available(iOS 11.0, tvOS 11.0, *)\n"
                out += "extension UIKit.UIColor {\n\n"
                for asset in colors {
                    let lit = escapeLiteral(asset.name)
                    out += "    /// The \"\(lit)\" asset catalog color.\n"
                    out += "    static var \(escapedSwiftName(asset.name)): UIKit.UIColor {\n"
                    out += "        UIKit.UIColor(named: \"\(lit)\", in: resourceBundle, compatibleWith: nil)!\n"
                    out += "    }\n\n"
                }
                out += "}\n#endif\n\n"

                out += "#if canImport(SwiftUI)\n"
                out += "@available(iOS 13.0, macOS 10.15, tvOS 13.0, watchOS 6.0, *)\n"
                out += "extension SwiftUI.Color {\n\n"
                for asset in colors {
                    let lit = escapeLiteral(asset.name)
                    out += "    /// The \"\(lit)\" asset catalog color.\n"
                    out += "    static var \(escapedSwiftName(asset.name)): SwiftUI.Color {\n"
                    out += "        SwiftUI.Color(\"\(lit)\", bundle: resourceBundle)\n"
                    out += "    }\n\n"
                }
                out += "}\n#endif\n\n"
            }

            if !images.isEmpty {
                out += "// MARK: - Image Extensions -\n\n"
                out += "#if canImport(AppKit) && !targetEnvironment(macCatalyst)\n"
                out += "@available(macOS 10.7, *)\n"
                out += "extension AppKit.NSImage {\n\n"
                for asset in images {
                    let lit = escapeLiteral(asset.name)
                    out += "    /// The \"\(lit)\" asset catalog image.\n"
                    out += "    static var \(escapedSwiftName(asset.name)): AppKit.NSImage {\n"
                    out += "        resourceBundle.image(forResource: \"\(lit)\")!\n"
                    out += "    }\n\n"
                }
                out += "}\n#endif\n\n"

                out += "#if canImport(UIKit) && !os(watchOS)\n"
                out += "@available(iOS 11.0, tvOS 11.0, *)\n"
                out += "extension UIKit.UIImage {\n\n"
                for asset in images {
                    let lit = escapeLiteral(asset.name)
                    out += "    /// The \"\(lit)\" asset catalog image.\n"
                    out += "    static var \(escapedSwiftName(asset.name)): UIKit.UIImage {\n"
                    out += "        UIKit.UIImage(named: \"\(lit)\", in: resourceBundle, compatibleWith: nil)!\n"
                    out += "    }\n\n"
                }
                out += "}\n#endif\n\n"

                out += "#if canImport(SwiftUI)\n"
                out += "@available(iOS 13.0, macOS 10.15, tvOS 13.0, watchOS 6.0, *)\n"
                out += "extension SwiftUI.Image {\n\n"
                for asset in images {
                    let lit = escapeLiteral(asset.name)
                    out += "    /// The \"\(lit)\" asset catalog image.\n"
                    out += "    static var \(escapedSwiftName(asset.name)): SwiftUI.Image {\n"
                    out += "        SwiftUI.Image(\"\(lit)\", bundle: resourceBundle)\n"
                    out += "    }\n\n"
                }
                out += "}\n#endif\n\n"
            }
        }
        return out
    }

    static func objc(_ assets: [Asset], bundleID: String) -> String {
        var out = """
        #import <Foundation/Foundation.h>

        #if __has_attribute(swift_private)
        #define AC_SWIFT_PRIVATE __attribute__((swift_private))
        #else
        #define AC_SWIFT_PRIVATE
        #endif

        /// The resource bundle ID.
        static NSString * const ACBundleID AC_SWIFT_PRIVATE = @"\(bundleID)";


        """
        for asset in assets.filter(\.isColor) + assets.filter({ !$0.isColor }) {
            let (what, prefix) = asset.isColor ? ("color", "ACColorName") : ("image", "ACImageName")
            out += "/// The \"\(asset.name)\" asset catalog \(what) resource.\n"
            out += "static NSString * const \(prefix)\(objcName(asset.name)) AC_SWIFT_PRIVATE = @\"\(asset.name)\";\n\n"
        }
        return out + "#undef AC_SWIFT_PRIVATE\n"
    }

    static func index(_ assets: [Asset]) throws -> Data {
        func entries(_ isColor: Bool) -> [[String: String]] {
            assets.filter { $0.isColor == isColor }.map {
                ["catalogPath": $0.catalogPath, "relativePath": $0.relativePath, "swiftSymbol": swiftName($0.name),
                 "objcSymbol": (isColor ? "ACColorName" : "ACImageName") + objcName($0.name)]
            }
        }
        let plist: [String: Any] = ["colors": entries(true), "images": entries(false), "symbols": [Any]()]
        return try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0)
    }
}
