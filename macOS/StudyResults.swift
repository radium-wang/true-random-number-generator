import SwiftUI

@MainActor
struct StudyPreview: View {
  @ObservedObject var store: GeneratorStore

  var body: some View {
    if let problem = store.catalogError {
      ContentUnavailableView {
        Label("Methods unavailable", systemImage: "exclamationmark.triangle")
      } description: {
        Text(problem)
      } actions: {
        Button("Try again") { store.loadCatalog() }
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity)
      .paper()
    } else if let entry = store.entry, let config = store.layoutConfig, let layout = store.layout,
      config.kind == entry.kind
    {
      GeometryReader { area in
        ScrollView {
          VStack(spacing: 15) {
            plan(entry, config, layout)
              .frame(minHeight: max(280, area.size.height - 171))
              .paper()
              .opacity(store.canGenerate || store.busy ? 1 : 0.55)
            SourcePlan(source: config.source, timing: config.timing)
              .frame(minHeight: 154)
              .paper()
          }
        }
        .scrollBounceBehavior(.basedOnSize)
      }
    } else {
      ProgressView("Calculating study layout").controlSize(.small)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
  }

  private func plan(_ method: StudyEntry, _ config: StudyConfig, _ layout: StudyLayout) -> some View
  {
    VStack(alignment: .leading, spacing: 14) {
      HStack(alignment: .firstTextBaseline, spacing: 10) {
        Text(method.title).font(.system(size: 20, weight: .semibold))
        Spacer(minLength: 0)
        if method.precision {
          Text(Display.precision(config.decimals)).font(.callout).foregroundStyle(.secondary)
        }
      }
      if config.kind == "random_mean" {
        meanPlan(method, config)
      } else {
        Text(method.about).font(.system(size: 13)).lineSpacing(2)
          .fixedSize(horizontal: false, vertical: true)
      }
      Text(layout.description).smallCaption()
      Divider()
      HStack(spacing: 15) {
        Metric("Output rows", layout.rows.formatted(), highlight: true)
        Metric("Columns", layout.columns.count.formatted())
        Metric("Est. first read", "\(layout.estimateBytes.formatted()) B")
          .help("Precise usage depends on the source and the sampling method.")
      }
      VStack(alignment: .leading, spacing: 8) {
        Text("Output fields").font(.callout.weight(.semibold))
        LazyVGrid(
          columns: [GridItem(.adaptive(minimum: 154), spacing: 7)], alignment: .leading, spacing: 7
        ) {
          ForEach(layout.columns.indices.prefix(9), id: \.self) { i in
            HStack(spacing: 7) {
              Text(String(i + 1)).font(.caption.monospacedDigit()).foregroundStyle(Palette.teal)
              Text(layout.columns[i]).font(.system(size: 12, weight: .medium, design: .monospaced))
                .lineLimit(1).minimumScaleFactor(0.7)
            }
            .padding(.horizontal, 8)
            .frame(maxWidth: .infinity, minHeight: 31, alignment: .leading)
            .background(Palette.inset, in: RoundedRectangle(cornerRadius: 6))
            .help(layout.columns[i])
          }
          if layout.columns.count > 9 {
            Text("+ \(layout.columns.count - 9) more").font(.callout).foregroundStyle(.secondary)
              .help(layout.columns.dropFirst(9).joined(separator: ", "))
          }
        }
      }
      Label(
        "At least \(layout.minimumBits.formatted()) bits for this plan. This sampling budget cannot establish source entropy.",
        systemImage: "info.circle"
      )
      .smallCaption()
    }
    .padding(20)
  }

  private func meanPlan(_ entry: StudyEntry, _ config: StudyConfig) -> some View {
    func name(_ key: String) -> String {
      entry.fields.first { $0.key == key }?.formatted(in: config.args) ?? "—"
    }
    return HStack(spacing: 11) {
      step("Mean parameter", name("mean_law"), "\(name("mean_low")) to \(name("mean_high"))")
      Image(systemName: "arrow.right").font(.callout).foregroundStyle(.secondary)
      step(
        "Response", name("response"),
        config.args["scope"] == "group" ? "Shared group mean" : "New mean per row")
      Image(systemName: "arrow.right").font(.callout).foregroundStyle(.secondary)
      step("Study size", "\(name("groups")) × \(config.count.formatted())", "Groups × observations")
    }
  }

  private func step(_ label: String, _ value: String, _ detail: String) -> some View {
    VStack(alignment: .leading, spacing: 5) {
      Text(label).font(.system(size: 11, weight: .medium)).foregroundStyle(.secondary)
      Text(value).font(.system(size: 15, weight: .semibold)).foregroundStyle(Palette.teal)
      Text(detail).font(.system(size: 11)).foregroundStyle(.secondary)
    }
    .lineLimit(1).minimumScaleFactor(0.7)
    .padding(11)
    .frame(maxWidth: .infinity, alignment: .leading)
    .background(Palette.teal.opacity(0.07), in: RoundedRectangle(cornerRadius: 9))
    .help(label + "  " + value + "  " + detail)
  }
}

@MainActor
struct StudyResults: View {
  @ObservedObject var store: GeneratorStore
  let shot: StudySnapshot
  private var batch: StudyBatch { shot.batch }
  private var name: String {
    store.catalog.first { $0.kind == batch.config.kind }?.title ?? batch.config.kind
  }

  var body: some View {
    VStack(spacing: 13) {
      summary
        .padding(.horizontal, 18).padding(.vertical, 14).paper()
      StudyTable(store: store, batch: batch)
        .padding(.horizontal, 18).padding(.vertical, 14).paper()
    }
  }

  private var summaryItems: [StudyMetric] {
    // Task and dimensions are already shown above the table. A study may
    // have user-defined categories named "Rows", so skip by position only.
    let details = batch.summary.enumerated().compactMap { index, metric -> StudyMetric? in
      switch (index, metric.label) {
      case (0, "Task"), (1, "Rows"), (2, "Columns"): return nil
      default: return metric
      }
    }
    return store.tableMeans + details
  }

  private var summary: some View {
    let items = summaryItems
    return VStack(alignment: .leading, spacing: 10) {
      HStack(spacing: 10) {
        Text(name).font(.system(size: 17, weight: .semibold)).lineLimit(1).minimumScaleFactor(0.75)
        Spacer()
        Label(batch.config.source.name, systemImage: batch.config.source.icon)
          .font(.callout).foregroundStyle(Palette.teal).lineLimit(1).minimumScaleFactor(0.76)
        Button("Source & checks") { store.showDetails = true }
          .disabled(store.busy)
          .help("View the complete summary, study parameters and source checks")
      }
      if store.imported || store.edited {
        Label(
          store.imported
            ? "Imported results. The settings at left are for your next run."
            : "Previous results. Generate again to use your new settings.",
          systemImage: "info.circle"
        )
        .font(.callout).foregroundStyle(Palette.caution)
      }
      Divider()
      HStack(spacing: 12) {
        Metric(
          "Rows × columns", "\(batch.rows.count.formatted()) × \(batch.layout.columns.count)",
          highlight: true)
        ForEach(items.indices.prefix(3), id: \.self) { i in
          let metric = items[i]
          Metric(metric.label, metric.value)
        }
      }
      if items.count > 3 {
        Button("View full summary") { store.showDetails = true }
          .buttonStyle(.plain).font(.callout).foregroundStyle(Palette.teal).disabled(store.busy)
      }
    }
  }
}

@MainActor
private struct StudyTable: View {
  @ObservedObject var store: GeneratorStore
  let batch: StudyBatch
  @State private var page = 0
  private let pageSize = 100
  private var columns: [String] { batch.layout.columns }
  private var first: Int { page * pageSize }
  private var last: Int { min(first + pageSize, batch.rows.count) }
  private var indexWidth: CGFloat { batch.rows.count > 9999 ? 54 : 40 }

  var body: some View {
    VStack(alignment: .leading, spacing: 11) {
      ResultActions(store: store, title: "Data")
      GeometryReader { area in
        let widths = columnWidths(available: area.size.width)
        ScrollView(.horizontal) {
          VStack(alignment: .leading, spacing: 0) {
            header(widths)
            ScrollView(.vertical) {
              LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(first..<last, id: \.self) { index in
                  tableRow(index, widths)
                }
              }
            }
            .frame(height: max(0, area.size.height - 31))
            .scrollBounceBehavior(.basedOnSize)
          }
        }
        .scrollBounceBehavior(.basedOnSize)
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .overlay {
          RoundedRectangle(cornerRadius: 8).strokeBorder(Palette.line).allowsHitTesting(false)
        }
      }
      .id(page)
      if batch.rows.count > pageSize {
        PageControls(page: $page, pageSize: pageSize, count: batch.rows.count)
      }
    }
  }

  private func columnWidths(available: CGFloat) -> [CGFloat] {
    let natural = columns.indices.map { i -> CGFloat in
      let longest = batch.rows[first..<last].reduce(columns[i].count) { count, row in
        max(count, row[i].prefix(42).reduce(0) { $0 + ($1.isASCII ? 1 : 2) })
      }
      return max(54, min(360, ceil(CGFloat(longest) * 7.35) + 18))
    }
    let total = natural.reduce(0, +)
    let usable = max(0, available - indexWidth - 1)
    if total <= usable {
      let spare = (usable - total) / CGFloat(max(1, columns.count))
      return natural.map { $0 + spare }
    }
    if usable >= total * 0.92 { return natural.map { $0 * usable / total } }
    return natural
  }

  private func header(_ widths: [CGFloat]) -> some View {
    HStack(spacing: 0) {
      Text("#").frame(width: indexWidth)
      ForEach(columns.indices, id: \.self) { i in
        Text(columns[i]).lineLimit(1).minimumScaleFactor(0.7)
          .frame(width: widths[i] - 16, alignment: .leading)
          .padding(.horizontal, 8)
      }
    }
    .font(.system(size: 12, weight: .semibold, design: .monospaced))
    .frame(height: 31).background(Palette.teal.opacity(0.09)).foregroundStyle(Palette.teal)
  }

  private func tableRow(_ index: Int, _ widths: [CGFloat]) -> some View {
    HStack(spacing: 0) {
      Text(String(index + 1)).font(.caption.monospacedDigit())
        .foregroundStyle(.secondary).frame(width: indexWidth)
      ForEach(columns.indices, id: \.self) { i in
        let text = batch.rows[index][i]
        Button {
          store.copy(text, "Copied \(columns[i]) in row \(index + 1)")
        } label: {
          Text(text).font(.system(size: 12, design: .monospaced)).lineLimit(1).minimumScaleFactor(
            0.84
          )
          .frame(width: widths[i] - 16, alignment: .leading)
          .padding(.horizontal, 8)
          .frame(height: 30).contentShape(Rectangle())
        }
        .buttonStyle(.plain).disabled(store.busy)
        .help(text).accessibilityLabel("Copy row \(index + 1), \(columns[i]), \(text)")
      }
    }
    .background(index.isMultiple(of: 2) ? Color.clear : Palette.inset)
  }
}
