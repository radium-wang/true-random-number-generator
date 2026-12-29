import AppKit
import Combine
import SwiftUI
import UniformTypeIdentifiers

enum BoundsMode: Int { case ends, centered }

struct Settings: Equatable {
  var distribution: Distribution = .uniform
  var source: Origin = .local
  var timing = true
  var bounds: BoundsMode = .ends
  var lower = "1"
  var upper = "100"
  var uniformMean = "50"
  var uniformRadius = "10"
  var normalMean = "50"
  var poissonMean = "7"
  var exponentialMean = "4"
  var normalSD = "8"
  var binomialTrials = "20"
  var binomialP = "0.3"
  var count = "20"
  var decimals = 0
  var applyRadius = false
  var radius = "10"
  var applyTolerance = false
  var tolerance = "0"

  func normalized(_ s: String) -> String {
    s.trimmingCharacters(in: .whitespacesAndNewlines)
      .folding(options: .widthInsensitive, locale: nil)
      .replacingOccurrences(of: "−", with: "-")
  }

  private func positiveInteger(_ s: String, field: String) throws -> Int {
    let text = normalized(s)
    guard !text.isEmpty, text.utf8.allSatisfy({ (48...57).contains($0) }),
      let n = Int(text), (1...100_000).contains(n)
    else {
      throw Problem("\(field) must be a whole number between 1 and 100,000.")
    }
    return n
  }

  func config() throws -> Config {
    var c = Config()
    c.distribution = distribution
    c.count = try positiveInteger(count, field: "Sample size")
    c.decimals = distribution.discrete ? 0 : decimals
    c.source = source
    c.timing = timing
    switch distribution {
    case .uniform:
      if bounds == .ends {
        c.lower = normalized(lower)
        c.upper = normalized(upper)
      } else {
        c.mean = normalized(uniformMean)
        c.radius = normalized(uniformRadius)
      }
    case .normal:
      c.mean = normalized(normalMean)
      c.sd = normalized(normalSD)
    case .poisson:
      c.mean = normalized(poissonMean)
    case .exponential:
      c.mean = normalized(exponentialMean)
    case .binomial:
      c.trials = try positiveInteger(binomialTrials, field: "Trials")
      c.probability = normalized(binomialP)
    }
    if distribution != .uniform && applyRadius { c.radius = normalized(radius) }
    if ((distribution == .uniform && bounds == .centered)
      || (distribution != .uniform && applyRadius)) && c.radius.isEmpty
    {
      throw Problem("Enter the maximum deviation per value.")
    }
    if applyTolerance {
      c.tolerance = normalized(tolerance)
      guard !c.tolerance.isEmpty else { throw Problem("Enter a tolerance for the sample mean.") }
    }
    let numbers = [c.lower, c.upper, c.mean, c.radius, c.sd, c.probability, c.tolerance]
    guard numbers.allSatisfy({ $0.utf8.count <= 28 }) else {
      throw Problem("Use up to 14 integer digits and 12 fractional digits.")
    }
    return c
  }
}

enum ExportKind: String, CaseIterable, Identifiable {
  case csv, txt, json
  var id: Self { self }
  var title: String {
    switch self {
    case .csv: localized("CSV spreadsheet")
    case .txt: localized("TXT plain text")
    case .json: localized("JSON with verification record")
    }
  }
  var fileType: UTType {
    switch self {
    case .csv: .commaSeparatedText
    case .txt: .plainText
    case .json: .json
    }
  }
  func contents(_ shot: Snapshot) -> Data {
    switch self {
    case .csv: Data(("value\r\n" + shot.batch.values.joined(separator: "\r\n") + "\r\n").utf8)
    case .txt: Data((shot.batch.values.joined(separator: "\n") + "\n").utf8)
    case .json: shot.data
    }
  }
}

enum WorkspaceTab: Int { case preview, result }

@MainActor
final class GeneratorStore: ObservableObject {
  @Published var language = AppLanguage.current {
    didSet {
      guard language != oldValue else { return }
      UserDefaults.standard.set(language.rawValue, forKey: AppLanguage.preferenceKey)
      // Changing a presentation preference must not sample again or alter a batch.
      if !busy { refresh(immediately: true) }
    }
  }
  @Published var settings = Settings() {
    didSet { if settings != oldValue { changed() } }
  }
  @Published var study = StudyDraft() {
    didSet { if study != oldValue { changed() } }
  }
  @Published private(set) var mode = WorkMode.basic
  @Published private(set) var catalog: [StudyEntry] = []
  @Published private(set) var catalogError: String?
  @Published private(set) var preview: Preview?
  private(set) var previewConfig: Config?
  @Published private(set) var layout: StudyLayout?
  private(set) var layoutConfig: StudyConfig?
  @Published private(set) var invalid: String?
  @Published private(set) var output: RunOutput? {
    didSet { calculateTableMeans() }
  }
  @Published private(set) var tableMeans: [StudyMetric] = []
  @Published private(set) var imported = false
  @Published var tab: WorkspaceTab = .preview
  @Published private(set) var progress: String?
  @Published private(set) var issue: String?
  @Published private(set) var note: String?
  @Published var showDetails = false
  @Published var showAbout = false
  @Published private(set) var copiedIndex: Int?

  private var arithmetic: Task<Void, Never>?
  private var checked: RequestPlan?
  private var loading: Task<Void, Never>?
  private var checking: Task<Void, Never>?
  private var running: Task<Void, Never>?
  private var feedback: Task<Void, Never>?
  private var revision = 0
  private var runID = 0
  private var switching = false
  private var drafts: [String: StudyDraft] = [:]
  private var lastMethod: [WorkMode: String] = [:]
  private var history: [WorkMode: (output: RunOutput, imported: Bool, tab: WorkspaceTab)] = [:]

  var busy: Bool { progress != nil }
  var canGenerate: Bool { checked != nil && !busy }
  var viewingResult: Bool { output != nil && tab == .result }
  var entries: [StudyEntry] { catalog.filter { $0.category == mode.rawValue } }
  var entry: StudyEntry? { entries.first { $0.kind == study.kind } }
  var edited: Bool { output != nil && output?.request != checked }
  var canReset: Bool {
    if mode == .basic { return settings != Settings() }
    return settings.source != .local || !settings.timing || study != StudyDraft(entry)
  }

  func start() {
    if catalog.isEmpty { loadCatalog() }
    if checked == nil && invalid == nil { refresh(immediately: true) }
  }

  func loadCatalog() {
    loading?.cancel()
    catalogError = nil
    loading = Task { [weak self] in
      do {
        let all = try await Engine.catalog()
        try Task.checkCancellation()
        guard let self else { return }
        guard !all.isEmpty else { throw Problem("The research catalog is empty.") }
        catalog = all
        if mode != .basic && entry == nil { select(mode, force: true) }
      } catch {
        if !Task.isCancelled { self?.catalogError = error.localizedDescription }
      }
    }
  }

  func select(_ destination: WorkMode, force: Bool = false) {
    guard !busy, destination != mode || force else { return }
    switching = true
    if !study.kind.isEmpty { drafts[study.kind] = study }
    if let output { history[mode] = (output, imported, tab) }
    mode = destination
    let method = entries.first { $0.kind == lastMethod[destination] } ?? entries.first
    study = method.flatMap { drafts[$0.kind] } ?? StudyDraft(method)
    if let method { lastMethod[destination] = method.kind }
    let saved = history[destination]
    output = saved?.output
    imported = saved?.imported ?? false
    tab = saved?.tab ?? .preview
    issue = nil
    note = nil
    copiedIndex = nil
    preview = nil
    layout = nil
    switching = false
    refresh(immediately: true)
  }

  func selectMethod(_ kind: String) {
    guard !busy, let next = entries.first(where: { $0.kind == kind }), next.kind != study.kind
    else { return }
    drafts[study.kind] = study
    lastMethod[mode] = kind
    layout = nil
    study = drafts[kind] ?? StudyDraft(next)
  }

  private func changed() {
    guard !switching else { return }
    issue = nil
    tab = .preview
    refresh()
  }

  private func request() throws -> RequestPlan {
    if mode == .basic { return .values(try settings.config()) }
    guard let entry else { throw Problem("Select a research method.") }
    return .study(try study.config(for: entry, settings: settings))
  }

  private func refresh(immediately: Bool = false) {
    checking?.cancel()
    checked = nil
    invalid = nil
    revision += 1
    let ticket = revision
    guard mode == .basic || entry != nil else { return }
    let plan: RequestPlan
    do { plan = try request() } catch {
      invalid = error.localizedDescription
      return
    }
    checking = Task { [weak self] in
      do {
        if !immediately { try await Task.sleep(for: .milliseconds(150)) }
        switch plan {
        case .values(let config):
          let model = try await Engine.preview(config)
          try Task.checkCancellation()
          guard let self, revision == ticket else { return }
          previewConfig = config
          preview = model
        case .study(let config):
          let model = try await Engine.studyPreview(config)
          try Task.checkCancellation()
          guard let self, revision == ticket else { return }
          layoutConfig = config
          layout = model
        }
        self?.checked = plan
        self?.invalid = nil
      } catch {
        guard let self, revision == ticket, !Task.isCancelled else { return }
        invalid = error.localizedDescription
      }
    }
  }

  func reset() {
    guard !busy else { return }
    switching = true
    if mode == .basic {
      settings = Settings()
    } else {
      study = StudyDraft(entry)
      settings.source = .local
      settings.timing = true
    }
    switching = false
    issue = nil
    tab = .preview
    refresh(immediately: true)
  }

  func generate() {
    guard let plan = checked, plan == (try? request()), !busy else { return }
    let ticket = prepare("Checking parameters")
    running = Task { [weak self] in
      do {
        let result = try await plan.generate { [weak self] message in
          await self?.update(message, ticket: ticket)
        }
        try Task.checkCancellation()
        self?.commit(result, fromFile: false, ticket: ticket)
      } catch { self?.fail(error, ticket: ticket) }
    }
  }

  private func prepare(_ startingText: String) -> Int {
    runID += 1
    feedback?.cancel()
    copiedIndex = nil
    note = nil
    issue = nil
    progress = startingText
    return runID
  }

  private func update(_ message: String, ticket: Int) {
    if runID == ticket && busy { progress = message }
  }

  private func commit(_ result: RunOutput, fromFile: Bool, ticket: Int) {
    guard ticket == runID else { return }
    progress = nil
    running = nil
    if fromFile {
      switch result {
      case .values: select(.basic)
      case .study(let shot):
        guard let method = catalog.first(where: { $0.kind == shot.batch.config.kind }),
          let destination = WorkMode(rawValue: method.category)
        else {
          issue = "The method in this batch is unavailable in the current catalog."
          return
        }
        select(destination)
        selectMethod(method.kind)
      }
    }
    output = result
    history[mode] = nil
    imported = fromFile
    tab = .result
    if fromFile { announce("Batch verified against its saved record") }
  }

  private func fail(_ error: Error, ticket: Int) {
    guard ticket == runID else { return }
    progress = nil
    running = nil
    if error is CancellationError {
      announce("Stopped")
    } else {
      issue = error.localizedDescription
    }
  }

  private func calculateTableMeans() {
    arithmetic?.cancel()
    tableMeans = []
    guard case .study(let shot) = output else { return }
    arithmetic = Task.detached(priority: .userInitiated) { [weak self] in
      let means = StudyStatistics.means(shot.batch)
      guard !Task.isCancelled else { return }
      await self?.publish(means, checksum: shot.id)
    }
  }

  private func publish(_ means: [StudyMetric], checksum: String) {
    if output?.id == checksum { tableMeans = means }
  }

  func cancel() {
    guard busy else { return }
    runID += 1
    running?.cancel()
    running = nil
    progress = nil
    announce("Stopped. No new results were saved.")
  }

  func shutDown() {
    runID += 1
    arithmetic?.cancel()
    loading?.cancel()
    checking?.cancel()
    running?.cancel()
    feedback?.cancel()
    if busy { progress = nil }
  }

  func clear() {
    guard !busy else { return }
    output = nil
    history[mode] = nil
    imported = false
    tab = .preview
    issue = nil
    copiedIndex = nil
    announce("Current results cleared")
  }

  func dismissIssue() { issue = nil }

  func announce(_ text: String, index: Int? = nil) {
    feedback?.cancel()
    note = text
    copiedIndex = index
    feedback = Task { [weak self] in
      do { try await Task.sleep(for: .seconds(2)) } catch { return }
      self?.note = nil
      self?.copiedIndex = nil
    }
  }

  func copy(_ string: String, _ confirmation: String, index: Int? = nil) {
    let pasteboard = NSPasteboard.general
    pasteboard.clearContents()
    if pasteboard.setString(string, forType: .string) {
      announce(confirmation, index: index)
    } else {
      issue = "Could not write to the clipboard."
    }
  }

  func copyAll() {
    guard let output, !busy else { return }
    let message: String
    switch output {
    case .values(let shot): message = "Copied \(shot.batch.values.count.formatted()) values"
    case .study(let shot): message = "Copied \(shot.batch.rows.count.formatted()) rows and headers"
    }
    copy(output.asText, message)
  }

  func export(_ kind: ExportKind) {
    guard let output, !busy else { return }
    let panel = NSSavePanel()
    panel.allowedContentTypes = [kind.fileType]
    panel.canCreateDirectories = true
    panel.isExtensionHidden = false
    panel.nameFieldStringValue = "samples-\(output.id.prefix(10)).\(kind.rawValue)"
    panel.prompt = localized("Export")
    switch (kind, output) {
    case (.json, _):
      panel.message = localized("Includes the full data, parameters, and verification record.")
    case (.txt, .study):
      panel.message = localized(
        "Saves a tab-separated table with headers. Export JSON for verification.")
    default:
      panel.message = localized("Saves data only. Export JSON to verify the batch later.")
    }
    let finish: (NSApplication.ModalResponse) -> Void = { [weak self] response in
      guard response == .OK, let url = panel.url, let self else { return }
      do {
        try output.contents(kind).write(to: url, options: .atomic)
        self.announce("Exported \(url.lastPathComponent)")
      } catch { self.issue = "Could not export the file. \(error.localizedDescription)" }
    }
    if let window = NSApp.keyWindow {
      panel.beginSheetModal(for: window, completionHandler: finish)
    } else {
      panel.begin(completionHandler: finish)
    }
  }

  func importFile() {
    guard !busy else { return }
    let panel = NSOpenPanel()
    panel.allowedContentTypes = [.json]
    panel.canChooseDirectories = false
    panel.allowsMultipleSelection = false
    panel.prompt = localized("Open and verify")
    panel.message = localized(
      "Recompute the saved checks locally. This will not capture new sensor data.")
    let finish: (NSApplication.ModalResponse) -> Void = { [weak self] response in
      guard response == .OK, let url = panel.url else { return }
      self?.checkFile(url)
    }
    if let window = NSApp.keyWindow {
      panel.beginSheetModal(for: window, completionHandler: finish)
    } else {
      panel.begin(completionHandler: finish)
    }
  }

  private func checkFile(_ url: URL) {
    guard !busy else { return }
    let ticket = prepare("Verifying the file on this Mac")
    running = Task { [weak self] in
      do {
        let data = try await Task.detached(priority: .userInitiated) {
          let scoped = url.startAccessingSecurityScopedResource()
          defer { if scoped { url.stopAccessingSecurityScopedResource() } }
          let attrs = try url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
          let limit = 33_554_432
          guard attrs.isRegularFile == true, (attrs.fileSize ?? 0) <= limit else {
            throw Problem("Choose a batch JSON file no larger than 32 MiB.")
          }
          let handle = try FileHandle(forReadingFrom: url)
          defer { try? handle.close() }
          let content = try handle.read(upToCount: limit + 1) ?? Data()
          guard content.count <= limit else { throw Problem("This file exceeds the 32 MiB limit.") }
          return content
        }.value
        try Task.checkCancellation()
        let result = try await RunOutput.verify(data)
        try Task.checkCancellation()
        if case .study = result, self?.catalog.isEmpty == true {
          let all = try await Engine.catalog()
          try Task.checkCancellation()
          self?.catalog = all
        }
        self?.commit(result, fromFile: true, ticket: ticket)
      } catch {
        self?.fail(error, ticket: ticket)
      }
    }
  }
}
