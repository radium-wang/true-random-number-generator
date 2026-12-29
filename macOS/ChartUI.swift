import SwiftUI

enum Display {
  static func decimal(_ number: Double, digits: Int = 6) -> String {
    if number == 0 { return "0" }
    if abs(number) < pow(10, -Double(digits)) {
      return String(format: "%.4g", number)
    }
    return number.formatted(.number.grouping(.never).precision(.fractionLength(0...digits)))
  }

  static func probability(_ value: Double) -> String { decimal(value * 100, digits: 4) + "%" }

  // A midpoint can have one more fractional digit than either endpoint.
  // Keep the user-entered decimal precision when showing the constraint.
  static func baseline(_ config: Config, fallback: Double) -> String {
    func parse(_ text: String) -> Decimal? {
      Decimal(
        string: text.trimmingCharacters(in: .whitespacesAndNewlines),
        locale: Locale(identifier: "en_US_POSIX"))
    }
    let value: Decimal?
    switch config.distribution {
    case .uniform where config.radius.isEmpty:
      value = parse(config.lower).flatMap { lo in parse(config.upper).map { (lo + $0) / 2 } }
    case .binomial:
      value = parse(config.probability).map { $0 * Decimal(config.trials) }
    default:
      value = parse(config.mean)
    }
    guard let value, !value.isNaN else { return decimal(fallback, digits: 13) }
    return NSDecimalNumber(decimal: value).stringValue
  }

  static func mean(_ batch: Batch, digits: Int) -> String {
    let c = batch.config
    guard let sum = Decimal(string: batch.summary.sumUnits), c.count > 0 else {
      return decimal(batch.summary.mean, digits: digits)
    }
    let scale = Decimal(sign: .plus, exponent: c.decimals, significand: 1)
    var exact = sum / (Decimal(c.count) * scale)
    var shown = Decimal()
    NSDecimalRound(&shown, &exact, digits, .plain)
    if shown == 0 && exact != 0 { return decimal(batch.summary.mean, digits: digits) }
    return (shown == exact ? "" : "≈ ") + NSDecimalNumber(decimal: shown).stringValue
  }

  static func count(_ config: Config) -> String {
    localizedFormat("n = %@ · %@", config.count.formatted(), precision(config.decimals))
  }

  static func precision(_ decimals: Int) -> String {
    decimals == 0
      ? localized("Integer")
      : decimals == 1 ? localized("1 decimal") : localizedFormat("%lld decimals", decimals)
  }
}

// The Rust core uses inclusive, fixed-point endpoints. Reconstruct hover
// intervals in integer units so adjacent decimal bins never overlap.
private struct ChartData {
  let left: String
  let right: String
  let decimals: Int
  let heights: [Double]
  let rate: Bool
  let intervalMass: [Double]?
  let caption: String

  init(preview: Preview, config: Config) {
    left = preview.left
    right = preview.right
    decimals = config.decimals
    rate = true
    if let count = preview.choices, count > 0 {
      // When bins contain different numbers of grid points the bin
      // masses vary. Show the probability per grid point for uniform.
      heights = Array(repeating: 1 / Double(count), count: min(Int(count), 30))
      intervalMass = nil
      caption = localized("Probability per value")
    } else if let a = Int64(preview.left.replacingOccurrences(of: ".", with: "")),
      let b = Int64(preview.right.replacingOccurrences(of: ".", with: "")),
      b - a + 1 > Int64(preview.probabilities.count), !preview.probabilities.isEmpty
    {
      // Integer bins can contain different numbers of possible values.
      // A bin twice as wide should not create a spurious peak. Keep the
      // exact mass for the tooltip and plot its average per grid point.
      let span = b - a + 1
      let n = Int64(preview.probabilities.count)
      intervalMass = preview.probabilities
      heights = preview.probabilities.enumerated().map { i, mass in
        let lower = (Int64(i) * span + n - 1) / n
        let upper = ((Int64(i) + 1) * span + n - 1) / n
        return mass / Double(upper - lower)
      }
      caption = localized("Average probability per value · central range")
    } else {
      heights = preview.probabilities
      intervalMass = nil
      caption = localized("Probability per value · central range")
    }
  }

  init(batch: Batch) {
    left = batch.summary.min
    right = batch.summary.max
    decimals = batch.config.decimals
    rate = false
    intervalMass = nil
    heights = batch.summary.histogram.map(Double.init)
    caption = localized("Observed frequency")
  }

  func label(at index: Int) -> String {
    let n = Int64(heights.count)
    guard n > 0, heights.indices.contains(index),
      let a = Int64(left.replacingOccurrences(of: ".", with: "")),
      let b = Int64(right.replacingOccurrences(of: ".", with: ""))
    else { return caption }
    let width = b - a + 1
    let l = a + (Int64(index) * width + n - 1) / n
    let h = a + ((Int64(index) + 1) * width + n - 1) / n - 1
    let range = l == h ? fixed(l) : localizedFormat("%@ to %@", fixed(l), fixed(h))
    let value: String
    if !rate {
      value = Int(heights[index]).formatted()
    } else if l == h {
      value = Display.probability(heights[index])
    } else if let intervalMass {
      value =
        localizedFormat(
          "bin %@  ·  avg. %@", Display.probability(intervalMass[index]),
          Display.probability(heights[index]))
    } else {
      value = localizedFormat("each %@", Display.probability(heights[index]))
    }
    return range + "   ·   " + value
  }

  private func fixed(_ v: Int64) -> String {
    guard decimals > 0 else { return String(v) }
    let digits = String(v.magnitude)
    var padded = String(repeating: "0", count: max(0, decimals + 1 - digits.count)) + digits
    padded.insert(".", at: padded.index(padded.endIndex, offsetBy: -decimals))
    return (v < 0 ? "-" : "") + padded
  }
}

private struct Histogram: View {
  let data: ChartData
  @State private var hover: Int?

  var body: some View {
    let ceiling = data.heights.max() ?? 0
    let unit = data.rate ? Display.probability(ceiling) : Int(ceiling).formatted()
    VStack(alignment: .leading, spacing: 6) {
      HStack(spacing: 6) {
        RoundedRectangle(cornerRadius: 2).fill(Palette.bar).frame(width: 9, height: 9)
        Text(hover.map { data.label(at: $0) } ?? data.caption)
          .foregroundStyle(hover == nil ? Color.secondary : Palette.teal)
          .monospacedDigit().lineLimit(1).minimumScaleFactor(0.72)
        Spacer()
        Text(localizedFormat("Peak %@", unit)).monospacedDigit().foregroundStyle(.secondary)
      }
      .font(.system(size: 12, weight: .medium))
      GeometryReader { geo in
        Canvas { context, size in
          for i in 0...4 {
            let y = size.height * CGFloat(i) / 4
            var rule = Path()
            rule.move(to: .init(x: 0, y: y))
            rule.addLine(to: .init(x: size.width, y: y))
            context.stroke(
              rule, with: .color(Palette.line),
              style: StrokeStyle(lineWidth: 1, dash: i == 4 ? [] : [3, 4]))
          }
          guard ceiling > 0, !data.heights.isEmpty else { return }
          let pitch = size.width / CGFloat(data.heights.count)
          let width = max(1, min(64, pitch * (data.rate ? 0.82 : 0.76)))
          for (i, h) in data.heights.enumerated() where h > 0 {
            let height = size.height * CGFloat(h / ceiling) * 0.90
            let rect = CGRect(
              x: pitch * (CGFloat(i) + 0.5) - width / 2,
              y: size.height - height, width: width, height: height)
            let bar = Path(roundedRect: rect, cornerRadius: min(4, width / 4, height / 2))
            var layer = context
            layer.opacity = hover == nil || hover == i ? 1 : 0.48
            layer.fill(
              bar,
              with: .linearGradient(
                Gradient(
                  colors: data.rate
                    ? [Palette.bright.opacity(0.65), Palette.bar.opacity(0.18)]
                    : [Palette.bright, Palette.bar]),
                startPoint: CGPoint(x: 0, y: rect.minY), endPoint: CGPoint(x: 0, y: rect.maxY)
              ))
            if data.rate {
              let top = CGRect(
                x: rect.minX, y: rect.minY, width: width, height: min(3.5, rect.height))
              layer.fill(Path(roundedRect: top, cornerRadius: 1.7), with: .color(Palette.bar))
            }
          }
        }
        .contentShape(Rectangle())
        .onContinuousHover { phase in
          guard case .active(let p) = phase, geo.size.width > 0, !data.heights.isEmpty else {
            hover = nil
            return
          }
          let bucket = Int(p.x / geo.size.width * CGFloat(data.heights.count))
          hover = min(max(0, bucket), data.heights.count - 1)
        }
      }
      HStack {
        if data.left == data.right { Spacer() }
        Text(data.left)
        Spacer()
        if data.left != data.right { Text(data.right) }
      }
      .monospacedDigit().font(.caption).foregroundStyle(.secondary)
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(data.caption)
    .accessibilityValue(localizedFormat("From %@ to %@, peak %@", data.left, data.right, unit))
    .accessibilityChildren {
      ForEach(data.heights.indices, id: \.self) { index in Text(data.label(at: index)) }
    }
  }
}

struct Metric: View {
  let label: String
  let value: String
  var highlight = false

  init(_ label: String, _ value: String, highlight: Bool = false) {
    self.label = label
    self.value = value
    self.highlight = highlight
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 5) {
      Text(label).font(.system(size: 12)).foregroundStyle(.secondary).lineLimit(2)
        .minimumScaleFactor(0.78)
      Text(value)
        .font(.system(size: 20, weight: .semibold, design: .rounded).monospacedDigit())
        .foregroundStyle(highlight ? Palette.teal : Color.primary)
        .lineLimit(1).minimumScaleFactor(0.45)
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .accessibilityElement(children: .combine)
    .help(label + "  " + value)
  }
}

@MainActor
struct PreviewPanel: View {
  @ObservedObject var store: GeneratorStore

  var body: some View {
    if let invalid = store.invalid {
      ContentUnavailableView {
        Label(localized("Check your settings"), systemImage: "slider.horizontal.3")
      } description: {
        Text(localized(invalid))
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity)
      .paper()
    } else if store.mode != .basic {
      StudyPreview(store: store)
    } else if let model = store.preview, let config = store.previewConfig {
      GeometryReader { area in
        ScrollView {
          VStack(spacing: 15) {
            probabilityCard(model, config: config)
              .frame(minHeight: max(296, area.size.height - 164))
              .paper()
            SourcePlan(source: config.source, timing: config.timing).id(store.language)
              .frame(minHeight: 148)
              .paper()
          }
        }
        .scrollBounceBehavior(.basedOnSize)
      }
    } else {
      ProgressView(localized("Calculating preview")).controlSize(.small)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
  }

  private func probabilityCard(_ model: Preview, config: Config) -> some View {
    VStack(alignment: .leading, spacing: 16) {
      HStack(alignment: .firstTextBaseline) {
        Text(config.distribution.name).font(.system(size: 19, weight: .semibold))
        Text(model.constrained ? localized("Before mean constraint") : localized("Theoretical"))
          .font(.callout).foregroundStyle(Palette.teal)
        Spacer()
        Text(Display.count(config)).font(.callout.weight(.medium)).foregroundStyle(.secondary)
      }
      Histogram(data: ChartData(preview: model, config: config)).frame(minHeight: 95)
      Divider()
      HStack(spacing: 14) {
        Metric(
          localized("Target mean"), Display.baseline(config, fallback: model.target),
          highlight: true
        )
        .help(
          localized(
            "The reference for deviation limits. Rounding and truncation can shift the expected value."
          )
        )
        if let n = model.choices {
          Metric(localized("Possible values"), n.formatted())
        } else {
          Metric(localized("Output precision"), Display.precision(config.decimals))
        }
        if let bits = model.idealMinBits {
          Metric(
            localized("Model min-entropy"),
            localizedFormat("%@ bit", Display.decimal(bits, digits: 3)))
        } else {
          Metric(localized("Mean tolerance"), "± " + config.tolerance)
        }
      }
      Label {
        Text(
          model.constrained
            ? localized("Before the mean constraint. Conditioning can make values dependent.")
            : localized(
              "Rounding and truncation can shift the mean. Model min-entropy does not measure source entropy."
            )
        )
      } icon: {
        Image(systemName: model.constrained ? "exclamationmark.triangle" : "info.circle")
      }
      .smallCaption()
    }
    .padding(20)
    .opacity(store.canGenerate || store.busy ? 1 : 0.58)
  }

}

struct SourcePlan: View {
  let source: Origin
  let timing: Bool

  var body: some View {
    VStack(alignment: .leading, spacing: 13) {
      HStack {
        Text(localized("Acquisition")).font(.system(size: 15, weight: .semibold))
        Spacer()
        Text(
          source.online
            ? localized("Connects when you generate")
            : localized("Input is read only when you generate")
        )
        .font(.callout).foregroundStyle(.secondary)
      }
      HStack(spacing: 12) {
        planItem(source.icon, source.name)
        if timing {
          Image(systemName: "plus").foregroundStyle(.secondary).font(.caption)
          planItem("cpu", localized("Local timing"))
        }
        Image(systemName: "arrow.right").foregroundStyle(.secondary)
        planItem("waveform.path.ecg", localized("Check & extract"))
      }
      Text(
        timing
          ? localized(
            "CPU, memory and cached read timings supplement the source. Failed source checks stop generation."
          )
          : localized("Local timing is off. Failed source checks stop generation.")
      )
      .smallCaption()
    }
    .padding(.horizontal, 20).padding(.vertical, 16)
  }

  private func planItem(_ symbol: String, _ title: String) -> some View {
    HStack(spacing: 7) {
      Image(systemName: symbol).font(.system(size: 15, weight: .medium)).foregroundStyle(
        Palette.teal)
      Text(title).font(.system(size: 13, weight: .medium)).lineLimit(1).minimumScaleFactor(0.83)
    }
    .frame(maxWidth: .infinity, minHeight: 39)
    .background(Palette.teal.opacity(0.07), in: RoundedRectangle(cornerRadius: 9))
  }
}

@MainActor
struct BatchPanel: View {
  @ObservedObject var store: GeneratorStore
  let shot: Snapshot
  private var batch: Batch { shot.batch }

  var body: some View {
    GeometryReader { area in
      ScrollView {
        VStack(spacing: 13) {
          summary.compactCard()
          NumberGrid(store: store, shot: shot)
            .frame(
              height: max(192, area.size.height - (store.edited || store.imported ? 298 : 273))
            )
            .paper()
        }
        .frame(maxWidth: .infinity)
      }
      .scrollBounceBehavior(.basedOnSize)
    }
  }

  private var summary: some View {
    let stats = batch.summary
    let origin = batch.config.source
    return VStack(alignment: .leading, spacing: 10) {
      HStack(spacing: 10) {
        Text(batch.config.distribution.name).font(.system(size: 17, weight: .semibold))
        Text(Display.count(batch.config)).font(.callout).foregroundStyle(.secondary).lineLimit(1)
          .minimumScaleFactor(0.78)
        Spacer()
        Label(origin.name, systemImage: origin.icon).font(.callout).foregroundStyle(Palette.teal)
          .lineLimit(1).minimumScaleFactor(0.8)
        Button(localized("Source & checks")) { store.showDetails = true }.disabled(store.busy)
          .help(localized("View sampling parameters, device records and checksums"))
      }
      if store.imported || store.edited {
        Label(
          store.imported
            ? localized("Imported results. The settings at left are for your next run.")
            : localized("Previous results. Generate again to use your new settings."),
          systemImage: "info.circle"
        )
        .font(.callout).foregroundStyle(Palette.caution)
      }
      Histogram(data: ChartData(batch: batch)).frame(height: 108)
      HStack(spacing: 12) {
        Metric(localized("Sample mean"), Display.mean(batch, digits: 10), highlight: true)
        Metric(localized("Sample SD"), stats.sd.map { Display.decimal($0, digits: 8) } ?? "—")
        Metric(localized("Minimum"), stats.min)
        Metric(localized("Maximum"), stats.max)
        Metric(localized("Distinct"), stats.distinct.formatted())
      }
      Divider()
      Text(statusText(stats))
        .font(.callout)
        .foregroundStyle(stats.distributionStatus == "review" ? Palette.caution : Color.secondary)
        .fixedSize(horizontal: false, vertical: true)
    }
  }
}

extension View {
  fileprivate func compactCard() -> some View {
    self.padding(.horizontal, 18).padding(.vertical, 14).paper()
  }
}

func statusText(_ stats: Stats) -> String {
  switch stats.distributionStatus {
  case "small": localized("Fewer than 30 values. No distribution check was run.")
  case "constrained":
    localized(
      "A constrained mean can introduce dependence. The independent-sample check was skipped.")
  case "review":
    localized(
      "The distribution differs from the model beyond the reference limit. Review the batch details."
    )
  case "consistent":
    localized(
      "Distribution within the reference limit. This does not establish physical randomness.")
  default: localized("No distribution check is available for this batch.")
  }
}

@MainActor
private struct NumberGrid: View {
  @ObservedObject var store: GeneratorStore
  let shot: Snapshot
  @State private var page = 0
  @State private var hovered: Int?
  private let pageSize = 100
  private var values: [String] { shot.batch.values }
  private var pages: Int { max(1, (values.count + pageSize - 1) / pageSize) }
  private var first: Int { page * pageSize }
  private var last: Int { min(first + pageSize, values.count) }
  private var cellWidth: CGFloat {
    let longest = max(shot.batch.summary.min.count, shot.batch.summary.max.count)
    return max(77, CGFloat(longest) * 9 + 25)
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 11) {
      ResultActions(store: store, title: localized("Values"))
      ScrollView {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: cellWidth), spacing: 7)], spacing: 7) {
          ForEach(first..<last, id: \.self) { i in
            cell(i)
          }
        }
      }
      .scrollBounceBehavior(.basedOnSize)
      .frame(maxHeight: .infinity, alignment: .top)
      .id(page)
      .onChange(of: page) { _, _ in hovered = nil }
      if pages > 1 { PageControls(page: $page, pageSize: pageSize, count: values.count) }
    }
    .padding(.horizontal, 18).padding(.vertical, 14)
  }

  private func cell(_ index: Int) -> some View {
    let value = values[index]
    let focused = hovered == index || store.copiedIndex == index
    return Button {
      store.copy(value, localizedFormat("Copied value %lld", index + 1), index: index)
    } label: {
      Text(value).font(.system(size: 14, weight: .medium, design: .monospaced))
        .lineLimit(1).minimumScaleFactor(0.78)
        .foregroundStyle(focused ? Palette.teal : Color.primary)
        .frame(maxWidth: .infinity, minHeight: 34)
        .background(
          focused ? Palette.teal.opacity(0.1) : Palette.inset, in: RoundedRectangle(cornerRadius: 7)
        )
        .overlay {
          if focused {
            RoundedRectangle(cornerRadius: 7).strokeBorder(Palette.teal.opacity(0.5))
          }
        }
        .contentShape(RoundedRectangle(cornerRadius: 7))
    }
    .buttonStyle(.plain)
    .disabled(store.busy)
    .onHover { inside in
      if inside { hovered = index } else if hovered == index { hovered = nil }
    }
    .accessibilityLabel(localizedFormat("Copy value %lld, %@", index + 1, value))
    .help(localizedFormat("Copy value %lld", index + 1))
  }

}
@MainActor
struct ResultActions: View {
  @ObservedObject var store: GeneratorStore
  let title: String
  var body: some View {
    HStack(spacing: 9) {
      Text(title).font(.system(size: 16, weight: .semibold))
      Text(localized("Click a value to copy")).font(.caption).foregroundStyle(.secondary)
      Spacer()
      Button {
        store.copyAll()
      } label: {
        Label(localized("Copy all"), systemImage: "doc.on.doc")
      }
      .keyboardShortcut("c", modifiers: [.command, .shift])
      Menu {
        ForEach(ExportKind.allCases) { kind in
          Button(kind.title + "…") { store.export(kind) }
        }
      } label: {
        Label(localized("Export"), systemImage: "square.and.arrow.up")
      }
      .fixedSize()
      Button(role: .destructive) {
        store.clear()
      } label: {
        Image(systemName: "trash")
      }
      .help(localized("Clear these results and keep exported files"))
      .accessibilityLabel(localized("Clear results"))
    }
    .disabled(store.busy)
  }
}

struct PageControls: View {
  @Environment(\.locale) private var locale
  @Binding var page: Int
  let pageSize: Int
  let count: Int
  @State private var entry = "1"
  private var pages: Int { max(1, (count + pageSize - 1) / pageSize) }
  private var first: Int { page * pageSize }
  private var last: Int { min(first + pageSize, count) }

  var body: some View {
    HStack(spacing: 8) {
      Text(
        localizedFormat(
          "%@–%@ of %@", (first + 1).formatted(.number.locale(locale)),
          last.formatted(.number.locale(locale)), count.formatted(.number.locale(locale)))
      )
      .foregroundStyle(.secondary)
      Spacer()
      Button {
        move(to: page - 1)
      } label: {
        Image(systemName: "chevron.left")
      }
      .disabled(page == 0).accessibilityLabel(localized("Previous page"))
      TextField(localized("Page"), text: $entry)
        .multilineTextAlignment(.center)
        .frame(width: 46)
        .onSubmit {
          move(to: Int(entry).flatMap { (1...pages).contains($0) ? $0 - 1 : nil } ?? page)
        }
        .accessibilityLabel(localized("Page number")).help(
          localized("Enter a page number and press Return"))
      Text(localizedFormat("of %@", pages.formatted(.number.locale(locale)))).foregroundStyle(
        .secondary)
      Button {
        move(to: page + 1)
      } label: {
        Image(systemName: "chevron.right")
      }
      .disabled(page == pages - 1).accessibilityLabel(localized("Next page"))
    }
    .font(.callout).monospacedDigit()
  }

  private func move(to destination: Int) {
    page = min(max(0, destination), pages - 1)
    entry = String(page + 1)
  }
}
