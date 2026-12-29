import SwiftUI

@MainActor
struct StudyPreview: View {
  @ObservedObject var store: GeneratorStore

  var body: some View {
    if let problem = store.catalogError {
      ContentUnavailableView {
        Label(localized("Methods unavailable"), systemImage: "exclamationmark.triangle")
      } description: {
        Text(localized(problem))
      } actions: {
        Button(localized("Try again")) { store.loadCatalog() }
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
            SourcePlan(source: config.source, timing: config.timing).id(store.language)
              .frame(minHeight: 154)
              .paper()
          }
        }
        .scrollBounceBehavior(.basedOnSize)
      }
    } else {
      ProgressView(localized("Calculating study layout")).controlSize(.small)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
  }

  private func plan(_ method: StudyEntry, _ config: StudyConfig, _ layout: StudyLayout) -> some View
  {
    VStack(alignment: .leading, spacing: 14) {
      HStack(alignment: .firstTextBaseline, spacing: 10) {
        Text(localized(method.title)).font(.system(size: 20, weight: .semibold))
        Spacer(minLength: 0)
        if method.precision {
          Text(Display.precision(config.decimals)).font(.callout).foregroundStyle(.secondary)
        }
      }
      if config.kind == "random_mean" {
        meanPlan(method, config)
      } else {
        Text(localized(method.about)).font(.system(size: 13)).lineSpacing(2)
          .fixedSize(horizontal: false, vertical: true)
      }
      Text(localized(layout.description)).smallCaption()
      Divider()
      HStack(spacing: 15) {
        Metric(localized("Output rows"), layout.rows.formatted(), highlight: true)
        Metric(localized("Columns"), layout.columns.count.formatted())
        Metric(
          localized("Est. first read"), localizedFormat("%@ B", layout.estimateBytes.formatted())
        )
        .help(localized("Precise usage depends on the source and the sampling method."))
      }
      VStack(alignment: .leading, spacing: 8) {
        Text(localized("Output fields")).font(.callout.weight(.semibold))
        LazyVGrid(
          columns: [GridItem(.adaptive(minimum: 154), spacing: 7)], alignment: .leading, spacing: 7
        ) {
          ForEach(layout.columns.indices.prefix(9), id: \.self) { i in
            HStack(spacing: 7) {
              Text(String(i + 1)).font(.caption.monospacedDigit()).foregroundStyle(Palette.teal)
              Text(localized(layout.columns[i])).font(
                .system(size: 12, weight: .medium, design: .monospaced)
              )
              .lineLimit(1).minimumScaleFactor(0.7)
            }
            .padding(.horizontal, 8)
            .frame(maxWidth: .infinity, minHeight: 31, alignment: .leading)
            .background(Palette.inset, in: RoundedRectangle(cornerRadius: 6))
            .help(layout.columns[i])
          }
          if layout.columns.count > 9 {
            Text(localizedFormat("+ %lld more", layout.columns.count - 9)).font(.callout)
              .foregroundStyle(
                .secondary
              )
              .help(layout.columns.dropFirst(9).map(localized).joined(separator: ", "))
          }
        }
      }
      Label(
        localizedFormat(
          "At least %@ bits for this plan. This sampling budget cannot establish source entropy.",
          layout.minimumBits.formatted()),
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
      step(
        localized("Mean parameter"), name("mean_law"),
        localizedFormat("%@ to %@", name("mean_low"), name("mean_high")))
      Image(systemName: "arrow.right").font(.callout).foregroundStyle(.secondary)
      step(
        localized("Response"), name("response"),
        config.args["scope"] == "group"
          ? localized("Shared group mean") : localized("New mean per row"))
      Image(systemName: "arrow.right").font(.callout).foregroundStyle(.secondary)
      step(
        localized("Study size"), name("groups") + " × " + config.count.formatted(),
        localized("Groups × observations"))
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
    store.catalog.first { $0.kind == batch.config.kind }.map { localized($0.title) }
      ?? batch.config.kind
  }

  var body: some View {
    VStack(spacing: 13) {
      summary
        .padding(.horizontal, 18).padding(.vertical, 14).paper()
      StudyTable(store: store, batch: batch, columns: batch.layout.columns.map(localized))
        .padding(.horizontal, 18).padding(.vertical, 14).paper()
    }
  }

  private var summaryItems: [StudyMetric] {
    // Task and dimensions are already shown above the table. A study may
    // have user-defined categories named "Rows", so skip by position only.
    let details = batch.summary.enumerated().compactMap { index, metric -> StudyMetric? in
      switch (index, metric.label) {
      case (0, "Task"), (1, "Rows"), (2, "Columns"): return nil
      default: return batch.displayMetric(at: index)
      }
    }
    return store.tableMeans.map(\.localizedMean) + details
  }

  private var summary: some View {
    let items = summaryItems
    return VStack(alignment: .leading, spacing: 10) {
      HStack(spacing: 10) {
        Text(name).font(.system(size: 17, weight: .semibold)).lineLimit(1).minimumScaleFactor(0.75)
        Spacer()
        Label(batch.config.source.name, systemImage: batch.config.source.icon)
          .font(.callout).foregroundStyle(Palette.teal).lineLimit(1).minimumScaleFactor(0.76)
        Button(localized("Source & checks")) { store.showDetails = true }
          .disabled(store.busy)
          .help(localized("View the complete summary, study parameters and source checks"))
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
      Divider()
      HStack(spacing: 12) {
        Metric(
          localized("Rows × columns"),
          batch.rows.count.formatted() + " × " + batch.layout.columns.count.formatted(),
          highlight: true)
        ForEach(items.indices.prefix(3), id: \.self) { i in
          let metric = items[i]
          Metric(metric.label, metric.value)
        }
      }
      if items.count > 3 {
        Button(localized("View full summary")) { store.showDetails = true }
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
  let columns: [String]
  private var first: Int { page * pageSize }
  private var last: Int { min(first + pageSize, batch.rows.count) }
  private var indexWidth: CGFloat { batch.rows.count > 9999 ? 54 : 40 }

  var body: some View {
    VStack(alignment: .leading, spacing: 11) {
      ResultActions(store: store, title: localized("Data"))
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
      let nameWidth = columns[i].reduce(0) { $0 + ($1.isASCII ? 1 : 2) }
      let longest = batch.rows[first..<last].reduce(nameWidth) { count, row in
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
        Text(columns[i]).help(batch.layout.columns[i]).lineLimit(1).minimumScaleFactor(0.7)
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
          store.copy(text, localizedFormat("Copied row %lld, %@", index + 1, columns[i]))
        } label: {
          Text(text).font(.system(size: 12, design: .monospaced)).lineLimit(1).minimumScaleFactor(
            0.84
          )
          .frame(width: widths[i] - 16, alignment: .leading)
          .padding(.horizontal, 8)
          .frame(height: 30).contentShape(Rectangle())
        }
        .buttonStyle(.plain).disabled(store.busy)
        .help(text).accessibilityLabel(
          localizedFormat("Copy row %lld, %@, %@", index + 1, columns[i], text))
      }
    }
    .background(index.isMultiple(of: 2) ? Color.clear : Palette.inset)
  }
}

extension StudyBatch {
  // Only schema-defined labels are localizable. Later rows in a design
  // summary can hold user-defined category names such as "Scope" or "Rows".
  func displayMetric(at index: Int) -> StudyMetric {
    let item = summary[index]
    func localizedMetric(_ translateValue: Bool = false) -> StudyMetric {
      StudyMetric(
        label: localized(item.label), value: translateValue ? localized(item.value) : item.value)
    }
    switch (index, item.label) {
    case (0, "Task"): return localizedMetric(true)
    case (1, "Rows"), (2, "Columns"): return localizedMetric()
    case (2, "Mean draws") where config.kind == "random_mean": return localizedMetric()
    case (3, "Scope") where config.kind == "random_mean": return localizedMetric(true)
    default:
      if layout.columns == ["value"] && ["Minimum", "Maximum", "Sample mean"].contains(item.label) {
        return localizedMetric()
      }
      return item
    }
  }
}

extension StudyMetric {
  // Used exclusively for numeric statistics calculated from table columns.
  var localizedMean: StudyMetric {
    let prefix = "Mean of "
    let title =
      label.hasPrefix(prefix)
      ? localizedFormat("Mean of %@", localized(String(label.dropFirst(prefix.count))))
      : localized(label)
    return StudyMetric(label: title, value: value)
  }
}
