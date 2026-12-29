import Foundation
import SwiftUI

enum AppLanguage: String, CaseIterable, Identifiable {
  case system
  case english = "en"
  case chinese = "zh-Hans"

  static let preferenceKey = "TRNGAppLanguage"
  static var current: Self {
    Self(rawValue: UserDefaults.standard.string(forKey: preferenceKey) ?? "") ?? .system
  }
  var id: Self { self }
  var isChinese: Bool {
    switch self {
    case .chinese: true
    case .english: false
    case .system: Locale.preferredLanguages.first?.lowercased().hasPrefix("zh") == true
    }
  }
  var locale: Locale { Locale(identifier: isChinese ? "zh-Hans" : "en") }
  var name: String {
    switch self {
    case .system: localized("Follow system")
    case .english: "English"
    case .chinese: TextResources.chinese["Simplified Chinese"] ?? "Simplified Chinese"
    }
  }
}

private enum TextResources {
  // English is the stable source language for settings and saved records.
  // Only strings presented to the user pass through this layer.
  static let chinese: [String: String] = {
    var result = [String: String]()
    let dir = Bundle.main.resourceURL?.appendingPathComponent("zh-Hans.lproj")
    for table in ["Tasks", "Engine", "Interface", "Views"] {
      guard let path = dir?.appendingPathComponent(table + ".strings"),
        let contents = try? Data(contentsOf: path),
        let entries = try? PropertyListSerialization.propertyList(
          from: contents, options: [], format: nil) as? [String: String]
      else { continue }
      result.merge(entries) { _, value in value }
    }
    return result
  }()

  // Match known diagnostic templates from Rust and Swift, never a request's
  // free-text values. Named tokens may be reordered in translated messages.
  struct Template {
    let pattern: NSRegularExpression
    let translated: String
    let names: [String]
    init?(key: String, value: String) {
      let source = key as NSString
      let tokens = placeholder.matches(in: key, range: NSRange(location: 0, length: source.length))
      guard !tokens.isEmpty else { return nil }
      var fields: [String] = []
      var regex = "^"
      var offset = 0
      for token in tokens {
        let literal = source.substring(
          with: NSRange(location: offset, length: token.range.location - offset))
        let name = source.substring(with: token.range(at: 1))
        fields.append(name)
        regex += NSRegularExpression.escapedPattern(for: literal)
        regex += name == "i" || name == "code" ? "([0-9]+)" : "(.+?)"
        offset = NSMaxRange(token.range)
      }
      regex += NSRegularExpression.escapedPattern(for: source.substring(from: offset)) + "$"
      guard let matcher = try? NSRegularExpression(pattern: regex) else { return nil }
      pattern = matcher
      translated = value
      names = fields
    }
    func translate(_ text: String) -> String? {
      let source = text as NSString
      guard
        let match = pattern.firstMatch(in: text, range: NSRange(location: 0, length: source.length))
      else { return nil }
      var result = translated
      for (i, name) in names.enumerated() {
        let piece = source.substring(with: match.range(at: i + 1))
        let display: String
        if ["filename", "error", "code", "i", "count", "e"].contains(name) {
          display = piece
        } else {
          display =
            chinese[piece] ?? chinese[String(piece.prefix(1)).uppercased() + piece.dropFirst()]
            ?? piece
        }
        let token = "{" + name + "}"
        if name.isEmpty {
          if let range = result.range(of: token) { result.replaceSubrange(range, with: display) }
        } else {
          result = result.replacingOccurrences(of: token, with: display)
        }
      }
      return result
    }
  }
  static let placeholder = try! NSRegularExpression(pattern: #"\{([a-zA-Z0-9_]*)\}"#)
  static let templates: [Template] = chinese.keys.sorted {
    $0.count == $1.count ? $0 < $1 : $0.count > $1.count
  }.compactMap { key in
    guard let value = chinese[key] else { return nil }
    return Template(key: key, value: value)
  }
}

func localized(_ text: String) -> String {
  guard AppLanguage.current.isChinese, !text.isEmpty else { return text }
  if let exact = TextResources.chinese[text] { return exact }
  guard text.utf8.count <= 4096, text.utf8.contains(where: { $0 < 128 }) else { return text }
  for template in TextResources.templates {
    if let translated = template.translate(text) { return translated }
  }
  return text
}

func localizedFormat(_ format: String, _ args: CVarArg...) -> String {
  String(format: localized(format), arguments: args)
}

@MainActor
struct LanguagePicker: View {
  @ObservedObject var store: GeneratorStore
  var body: some View {
    Menu {
      Picker(localized("Language"), selection: $store.language) {
        ForEach(AppLanguage.allCases) { choice in
          Text(choice.name).tag(choice)
        }
      }
      .pickerStyle(.inline)
    } label: {
      HStack(spacing: 4) {
        Image(systemName: "globe")
        Text(store.language.isChinese ? localized("Chinese") : "EN")
      }
      .font(.system(size: 12, weight: .medium))
      .foregroundStyle(.primary)
    }
    .menuStyle(.borderlessButton)
    .fixedSize()
    .frame(width: 72, height: 28)
    .disabled(store.busy)
    .accessibilityLabel(localized("Language"))
    .help(localized("Language"))
  }
}
