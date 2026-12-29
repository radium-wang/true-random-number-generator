import Foundation

enum Distribution: String, Codable, CaseIterable, Identifiable {
  case uniform, normal, poisson, exponential, binomial
  var id: Self { self }
  var name: String {
    switch self {
    case .uniform: localized("Uniform")
    case .normal: localized("Normal")
    case .poisson: localized("Poisson")
    case .exponential: localized("Exponential")
    case .binomial: localized("Binomial")
    }
  }
  var discrete: Bool { self == .poisson || self == .binomial }
  var detail: String {
    switch self {
    case .uniform: localized("All values on the selected grid have the same probability.")
    case .normal: localized("Mean sets the center. Standard deviation sets the spread.")
    case .poisson: localized("Count events at a given average rate.")
    case .exponential: localized("Sample nonnegative waiting times.")
    case .binomial: localized("Count successes in a fixed number of trials.")
    }
  }
}

enum Origin: String, Codable, CaseIterable, Identifiable {
  case local, camera, microphone, hybrid, quantum, rdseed
  static var allCases: [Origin] {
    #if arch(x86_64)
      [.local, .camera, .microphone, .rdseed, .hybrid, .quantum]
    #else
      [.local, .camera, .microphone, .hybrid, .quantum]
    #endif
  }
  var online: Bool { self == .quantum || self == .hybrid }
  var id: Self { self }
  var name: String {
    switch self {
    case .local: localized("Camera + microphone")
    case .camera: localized("Built-in camera")
    case .microphone: localized("Built-in microphone")
    case .hybrid: localized("Local + quantum")
    case .quantum: localized("External quantum")
    case .rdseed: localized("Processor RDSEED")
    }
  }
}
struct Config: Codable, Equatable, Sendable {
  var distribution: Distribution = .uniform
  var count = 20
  var decimals = 0
  var lower = "1"
  var upper = "100"
  var mean = "50"
  var sd = "8"
  var radius = ""
  var trials = 20
  var probability = "0.3"
  var tolerance = ""
  var source: Origin = .local
  var timing = true
}

struct Preview: Decodable, Sendable {
  let target: Double
  let idealMinBits: Double?
  let left, right: String
  let probabilities: [Double]
  let choices: Int64?
  let constrained: Bool
}
struct Health: Decodable, Sendable {
  let bits, ones, transitions, longestRun, worst1024Deviation: Int64
}
struct Channel: Decodable, Sendable, Identifiable {
  let id: String
  let samples, changes, levels: Int
  let included: Bool
  var name: String {
    localized(
      [
        "mic": "Microphone differences", "camera": "Frame differences", "cpu": "CPU timing",
        "memory": "Memory access", "cached_read": "Cached reads",
      ][id] ?? id)
  }
}
struct SensorHealth: Decodable, Sendable, Identifiable {
  let id: String
  let worstSymbolPpm, longestIdentical: Int
}
struct Receipt: Decodable, Sendable {
  let sensors: [SensorHealth]
  let source: String
  let deliveredBytes, usableBytes, usedBits, blocks: Int
  let incoming: Health?
  let localConditioned: Health?
  let conditioned: Health
  let channels: [Channel]
  let inputCommitment: String
  let firstResponseS, lastResponseS: TimeInterval
}
struct Stats: Decodable, Sendable {
  let min, max: String
  let mean, target, deviation: Double
  let sd: Double?
  let sumUnits: String
  let distinct: Int
  let dkwD, dkwLimit: Double?
  let distributionStatus: String
  let histogram: [Int]
  var status: String {
    switch distributionStatus {
    case "consistent": localized("Within DKW band")
    case "review": localized("Review distribution")
    case "small": localized("Fewer than 30 values")
    default: localized("Conditional sample")
    }
  }
}
struct Batch: Decodable, Sendable {
  let created: TimeInterval
  let config: Config
  let summary: Stats
  let values: [String]
  let attempts: Int
  let receipt: Receipt
  let checksum: String
}
struct Snapshot: Sendable, Identifiable {
  let batch: Batch
  let data: Data
  var id: String { batch.checksum }
}

// Exactly one invocation per operation. Requests travel through anonymous pipes.
private final class Invocation: @unchecked Sendable {
  private let lock = NSLock()
  private let process = Process()
  private var cancelled = false
  func cancel() {
    lock.lock()
    defer { lock.unlock() }
    cancelled = true
    if process.isRunning { process.terminate() }
  }
  func run(_ command: String, _ argument: Data) throws -> Data {
    guard let url = Bundle.main.url(forAuxiliaryExecutable: "trng") else {
      throw Problem("Rust engine missing. Rebuild the complete app.")
    }
    process.executableURL = url
    process.arguments = [command, "-"]
    let input = Pipe()
    let out = Pipe()
    let err = Pipe()
    process.standardInput = input
    process.standardOutput = out
    process.standardError = err
    lock.lock()
    if cancelled {
      lock.unlock()
      throw CancellationError()
    }
    do { try process.run() } catch {
      lock.unlock()
      throw error
    }
    lock.unlock()
    do { try input.fileHandleForWriting.write(contentsOf: argument) } catch {
      try? input.fileHandleForWriting.close()
      cancel()
      throw error
    }
    try input.fileHandleForWriting.close()
    let data = out.fileHandleForReading.readDataToEndOfFile()
    let errors = err.fileHandleForReading.readDataToEndOfFile()
    process.waitUntilExit()
    try Task.checkCancellation()
    if process.terminationStatus != 0 {
      let why = String(data: errors, encoding: .utf8)?.trimmingCharacters(
        in: .whitespacesAndNewlines)
      throw Problem(why?.isEmpty == false ? why! : "Physical input unavailable. Sampling stopped.")
    }
    return data
  }
}

enum Engine {
  static func decode<T: Decodable>(_ type: T.Type, from data: Data) throws -> T {
    let decoder = JSONDecoder()
    decoder.keyDecodingStrategy = .convertFromSnakeCase
    return try decoder.decode(type, from: data)
  }

  private static func invoke(_ command: String, _ data: Data) async throws -> Data {
    let call = Invocation()
    let work = Task.detached(priority: .userInitiated) { try call.run(command, data) }
    return try await withTaskCancellationHandler {
      try await work.value
    } onCancel: {
      work.cancel()
      call.cancel()
    }
  }
  private static func prepare(_ source: Origin, progress: @Sendable (String) async -> Void)
    async throws
  {
    try Task.checkCancellation()
    if [.local, .camera, .hybrid].contains(source) {
      await progress("Preparing the built-in camera")
      try Task.checkCancellation()
      try await PhysicalAccess.authorize(true)
    }
    if [.local, .microphone, .hybrid].contains(source) {
      await progress("Preparing the built-in microphone")
      try Task.checkCancellation()
      try await PhysicalAccess.authorize(false)
    }
    try Task.checkCancellation()
    switch source {
    case .rdseed: await progress("Reading and checking CPU hardware input")
    case .quantum: await progress("Receiving and checking quantum data")
    case .hybrid: await progress("Combining quantum data with local sensor input")
    default: await progress("Sampling and checking local sensor input")
    }
  }
  static func preview(_ config: Config) async throws -> Preview {
    let data = try await invoke("check", JSONEncoder().encode(config))
    return try decode(Preview.self, from: data)
  }
  static func generate(_ config: Config, progress: @Sendable (String) async -> Void) async throws
    -> Snapshot
  {
    _ = try await preview(config)
    try await prepare(config.source, progress: progress)
    let payload = try JSONEncoder().encode(config)
    let data = try await invoke("generate", payload)
    let batch = try decode(Batch.self, from: data)
    guard batch.config == config else {
      throw Problem("The parameters returned by the core do not match this request.")
    }
    return Snapshot(batch: batch, data: data)
  }
  static func verify(_ data: Data) async throws -> Snapshot {
    guard data.count <= 33_554_432 else { throw Problem("This file exceeds the 32 MiB limit.") }
    _ = try await invoke("verify", data)
    return try Snapshot(batch: decode(Batch.self, from: data), data: data)
  }
}

struct StudyChoice: Codable, Sendable, Hashable, Identifiable {
  let key, label: String
  var id: String { key }
}
struct StudyField: Codable, Sendable, Identifiable, Hashable {
  let key, label, style, initial, hint: String
  let choices: [StudyChoice]
  let whenKey, whenValue: String
  var id: String { key }
}
struct StudyEntry: Decodable, Sendable, Identifiable, Hashable {
  let kind, category, title, about, countLabel: String
  let defaultCount, defaultDecimals: Int
  let precision: Bool
  let fields: [StudyField]
  var id: String { kind }
}
struct StudyConfig: Codable, Sendable, Equatable {
  var kind: String
  var count, decimals: Int
  var source: Origin
  var timing: Bool
  var args: [String: String]
}
struct StudyLayout: Decodable, Sendable, Equatable {
  let columns: [String]
  let rows: Int
  let description: String
  let minimumBits: UInt64
  let estimateBytes: Int
}
struct StudyMetric: Decodable, Sendable, Hashable {
  let label, value: String
}
struct StudyBatch: Decodable, Sendable {
  let version: Int
  let created: TimeInterval
  let config: StudyConfig
  let layout: StudyLayout
  let rows: [[String]]
  let summary: [StudyMetric]
  let receipt: Receipt
  let checksum: String
}
struct StudySnapshot: Sendable, Identifiable {
  let batch: StudyBatch
  let data: Data
  var id: String { batch.checksum }
}

extension Engine {
  static func catalog() async throws -> [StudyEntry] {
    let data = try await invoke("catalog", Data())
    return try decode([StudyEntry].self, from: data)
  }
  static func studyPreview(_ config: StudyConfig) async throws -> StudyLayout {
    let data = try await invoke("plan", JSONEncoder().encode(config))
    return try decode(StudyLayout.self, from: data)
  }
  static func studyGenerate(_ config: StudyConfig, progress: @Sendable (String) async -> Void)
    async throws -> StudySnapshot
  {
    _ = try await studyPreview(config)
    try await prepare(config.source, progress: progress)
    let data = try await invoke("study", JSONEncoder().encode(config))
    let batch = try decode(StudyBatch.self, from: data)
    guard batch.config == config else {
      throw Problem("The parameters returned by the core do not match this request.")
    }
    return StudySnapshot(batch: batch, data: data)
  }
  static func studyVerify(_ data: Data) async throws -> StudySnapshot {
    guard data.count <= 33_554_432 else { throw Problem("This file exceeds the 32 MiB limit.") }
    _ = try await invoke("verify", data)
    return try StudySnapshot(batch: decode(StudyBatch.self, from: data), data: data)
  }
}
