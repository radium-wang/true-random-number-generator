import Foundation

enum WorkMode: String, CaseIterable, Identifiable {
  case basic = "Basic samples"
  case means = "Random means"
  case distributions = "Distributions"
  case design = "Experimental design"
  case multivariate = "Multivariate"

  var id: Self { self }
  var title: String { localized(self == .design ? "Study design" : rawValue) }
  var icon: String {
    switch self {
    case .basic: "number"
    case .means: "plusminus"
    case .distributions: "chart.bar.xaxis"
    case .design: "square.grid.2x2"
    case .multivariate: "tablecells"
    }
  }
}

extension StudyField {
  func visible(in args: [String: String]) -> Bool {
    whenKey.isEmpty || args[whenKey] == whenValue
  }

  func formatted(in args: [String: String]) -> String {
    let arg = args[key] ?? initial
    if style == "toggle" { return localized(arg == "true" ? "On" : "Off") }
    if style == "choice" {
      return choices.first { $0.key == arg }.map { localized($0.label) } ?? arg
    }
    if style == "lines" {
      if key == "correlation" && arg.count < 512 { return arg }
      let count = arg.split(whereSeparator: \.isNewline).count
      return count == 1 ? localized("1 line") : localizedFormat("%@ lines", count.formatted())
    }
    return arg.isEmpty ? "—" : arg
  }
}

struct StudyDraft: Equatable {
  let kind: String
  var count: String
  var decimals: Int
  var args: [String: String]

  init(_ entry: StudyEntry? = nil) {
    kind = entry?.kind ?? ""
    count = String(entry?.defaultCount ?? 0)
    decimals = entry?.defaultDecimals ?? 0
    args = Dictionary(uniqueKeysWithValues: (entry?.fields ?? []).map { ($0.key, $0.initial) })
  }

  var countResponse: Bool {
    kind == "random_mean" && ["poisson", "bernoulli"].contains(args["response"] ?? "")
  }

  mutating func set(_ field: StudyField, value: String, entry: StudyEntry) {
    args[field.key] = value
    // A hidden option must not silently alter the requested sampling law.
    for item in entry.fields where !item.visible(in: args) {
      args[item.key] = item.initial
    }
  }

  func config(for entry: StudyEntry, settings: Settings) throws -> StudyConfig {
    guard kind == entry.kind else { throw Problem("Select a method to continue.") }
    let text = settings.normalized(count)
    guard !text.isEmpty, text.utf8.allSatisfy({ (48...57).contains($0) }), let n = Int(text) else {
      throw Problem(localizedFormat("Enter a whole number for %@.", localized(entry.countLabel)))
    }
    var arguments = args
    for field in entry.fields {
      guard field.visible(in: args) else {
        arguments[field.key] = field.initial
        continue
      }
      let value = args[field.key] ?? field.initial
      switch field.style {
      case "number": arguments[field.key] = settings.normalized(value)
      case "lines": arguments[field.key] = value.replacingOccurrences(of: "\r\n", with: "\n")
      default: arguments[field.key] = value
      }
    }
    let precision = entry.precision ? decimals : entry.defaultDecimals
    return StudyConfig(
      kind: kind, count: n, decimals: countResponse ? 0 : precision,
      source: settings.source, timing: settings.timing, args: arguments)
  }
}

enum RequestPlan: Equatable, Sendable {
  case values(Config)
  case study(StudyConfig)

  func generate(_ progress: @Sendable (String) async -> Void) async throws -> RunOutput {
    switch self {
    case .values(let config): .values(try await Engine.generate(config, progress: progress))
    case .study(let config): .study(try await Engine.studyGenerate(config, progress: progress))
    }
  }
}

enum RunOutput: Sendable, Identifiable {
  case values(Snapshot)
  case study(StudySnapshot)

  var id: String {
    switch self {
    case .values(let shot): shot.id
    case .study(let shot): shot.id
    }
  }

  var request: RequestPlan {
    switch self {
    case .values(let shot): .values(shot.batch.config)
    case .study(let shot): .study(shot.batch.config)
    }
  }

  var source: Origin {
    switch self {
    case .values(let shot): shot.batch.config.source
    case .study(let shot): shot.batch.config.source
    }
  }

  var receipt: Receipt {
    switch self {
    case .values(let shot): shot.batch.receipt
    case .study(let shot): shot.batch.receipt
    }
  }

  var asText: String {
    switch self {
    case .values(let shot): return shot.batch.values.joined(separator: "\n")
    case .study(let shot):
      var text = shot.batch.layout.columns.joined(separator: "\t")
      for row in shot.batch.rows {
        text.append("\n")
        text.append(row.joined(separator: "\t"))
      }
      return text
    }
  }

  private static func csvCell(_ value: String) -> String {
    guard value.contains(where: { $0 == "," || $0 == "\"" || $0.isNewline }) else { return value }
    return "\"" + value.replacingOccurrences(of: "\"", with: "\"\"") + "\""
  }

  func contents(_ kind: ExportKind) -> Data {
    switch self {
    case .values(let shot): return kind.contents(shot)
    case .study(let shot):
      switch kind {
      case .json: return shot.data
      case .txt: return Data((asText + "\n").utf8)
      case .csv:
        var text = shot.batch.layout.columns.map(Self.csvCell).joined(separator: ",") + "\r\n"
        for row in shot.batch.rows {
          text.append(row.map(Self.csvCell).joined(separator: ","))
          text.append("\r\n")
        }
        return Data(text.utf8)
      }
    }
  }

  static func verify(_ data: Data) async throws -> RunOutput {
    struct Header: Decodable { let version: Int }
    let header = try JSONDecoder().decode(Header.self, from: data)
    switch header.version {
    case 1: return .values(try await Engine.verify(data))
    case 2: return .study(try await Engine.studyVerify(data))
    default: throw Problem("This batch uses an unsupported file version.")
    }
  }
}

// These descriptive statistics are derived locally. They never replace the
// core's verified summary or change the bytes of a saved JSON batch.
enum StudyStatistics {
  static func means(_ batch: StudyBatch) -> [StudyMetric] {
    guard !batch.rows.isEmpty else { return [] }
    let columns = batch.layout.columns
    let targets: [(Int, String)]
    switch batch.config.kind {
    case "random_mean":
      guard let response = columns.firstIndex(of: "value"),
        let parameter = columns.firstIndex(of: "mean_parameter")
      else { return [] }
      targets = [(response, "Sample mean"), (parameter, "Avg. mean parameter")]
    case "matrix", "mv_normal", "dirichlet", "multinomial":
      targets = columns.enumerated().map { ($0.offset, "Mean of " + $0.element) }
    default: return []
    }
    let locale = Locale(identifier: "en_US_POSIX")
    var sums = Array(repeating: Decimal.zero, count: targets.count)
    for row in batch.rows {
      if Task.isCancelled { return [] }
      for (index, target) in targets.enumerated() {
        guard row.indices.contains(target.0),
          let value = Decimal(string: row[target.0], locale: locale),
          !value.isNaN
        else { return [] }
        sums[index] += value
      }
    }
    return targets.enumerated().map { index, target in
      var exact = sums[index] / Decimal(batch.rows.count)
      var rounded = Decimal()
      NSDecimalRound(&rounded, &exact, 15, .plain)
      let value = (rounded == exact ? "" : "≈ ") + NSDecimalNumber(decimal: rounded).stringValue
      return StudyMetric(label: target.1, value: value)
    }
  }
}
