import SwiftUI

@MainActor
struct BatchDetails: View {
  @ObservedObject var store: GeneratorStore
  let output: RunOutput
  @Environment(\.dismiss) private var dismiss
  private var receipt: Receipt { output.receipt }

  var body: some View {
    VStack(spacing: 0) {
      HStack(alignment: .firstTextBaseline) {
        Text(localized("Source & checks")).font(.system(size: 21, weight: .semibold))
        Spacer()
        Text(store.imported ? localized("Imported batch") : localized("Generated here"))
          .font(.callout.weight(.medium)).foregroundStyle(Palette.teal)
      }
      .padding(20)
      Divider()
      ScrollView {
        VStack(alignment: .leading, spacing: 18) {
          switch output {
          case .values(let shot): sampleInfo(shot.batch)
          case .study(let shot): studyInfo(shot.batch)
          }
          group(localized("Source record"), icon: output.source.icon) {
            row(
              localized("Primary source"),
              output.source.name + " · " + (output.source.online ? "lfdr.de" : localized("Offline"))
            )
            row(localized("Input"), localizedFormat("%@ bytes", receipt.deliveredBytes.formatted()))
            row(
              localized("Available after processing"),
              localizedFormat("%@ bytes", receipt.usableBytes.formatted()))
            row(
              localized("Consumed"),
              localizedFormat(
                "%@ bits · %@ blocks", receipt.usedBits.formatted(), receipt.blocks.formatted()))
            if !receipt.channels.isEmpty {
              Divider()
              channelTable
              Text(
                localized(
                  "Changes count unequal consecutive timings or nonzero sensor differences. These counts do not estimate entropy."
                )
              )
              .smallCaption()
            }
            if !receipt.sensors.isEmpty {
              Divider()
              sensorTable
              Text(
                localized(
                  "Peak share is the largest fraction of one difference value in any window. The microphone check uses the low byte."
                )
              )
              .smallCaption()
            }
            if let local = receipt.localConditioned {
              Divider()
              bitHealth(localized("Processed local data"), local)
            }
            if let incoming = receipt.incoming {
              Divider()
              bitHealth(
                output.source == .rdseed ? localized("Processor input") : localized("Remote input"),
                incoming)
            }
            Divider()
            bitHealth(localized("Final input stream"), receipt.conditioned)
          }
          group(localized("Verification record"), icon: "doc.text.magnifyingglass") {
            digest(localized("Input commitment"), receipt.inputCommitment)
            digest(localized("Batch checksum"), output.id)
            Text(
              localized(
                "The values and checks match the saved record. No raw sensor media is included. Checksums cannot authenticate a device or prove randomness."
              )
            )
            .smallCaption()
          }
        }
        .padding(20)
      }
      .background(Palette.canvas)
      Divider()
      HStack {
        if let note = store.note {
          Text(localized(note)).font(.callout).foregroundStyle(Palette.teal).lineLimit(1)
        }
        Spacer()
        Button(localized("Done")) { dismiss() }.keyboardShortcut(.defaultAction)
      }
      .padding(.horizontal, 20).padding(.vertical, 14)
    }
    .frame(width: 620, height: 536)
    .background(Palette.paper)
    .tint(Palette.teal)
  }

  private func timestamp(_ seconds: TimeInterval) -> String {
    let style = Date.FormatStyle(date: .abbreviated, time: .standard, locale: store.language.locale)
      .timeZone()
    return Date(timeIntervalSince1970: seconds).formatted(style)
  }

  private func sampleInfo(_ batch: Batch) -> some View {
    let config = batch.config
    return Group {
      group(localized("Sample parameters"), icon: "slider.horizontal.3") {
        row(
          localized("Generated"),
          timestamp(batch.created))
        row(localized("Distribution"), config.distribution.name + " · " + Display.count(config))
        row(localized("Parameters"), parameters(config))
        if config.distribution != .uniform && !config.radius.isEmpty {
          row(localized("Maximum deviation per value"), "± " + config.radius)
        }
        row(
          localized("Sample mean tolerance"),
          config.tolerance.isEmpty ? localized("Off") : "± " + config.tolerance)
        row(localized("Attempts"), batch.attempts.formatted())
      }
      group(localized("Sample summary"), icon: "chart.bar.xaxis") {
        row(localized("Target mean"), Display.baseline(config, fallback: batch.summary.target))
        row(localized("Sample mean"), Display.mean(batch, digits: 15))
        row(
          localized("Absolute mean deviation"), Display.decimal(batch.summary.deviation, digits: 12)
        )
        if let value = batch.summary.dkwD, let limit = batch.summary.dkwLimit {
          row(
            localized("Maximum CDF difference"),
            localizedFormat("%@  ·  Limit %@", Display.decimal(value), Display.decimal(limit)))
        }
        Text(
          localized(
            "The mean target comes from the original parameters. Rounding or truncation can change the expected value."
          )
        ).smallCaption()
        Text(statusText(batch.summary)).smallCaption()
      }
    }
  }

  private func studyInfo(_ batch: StudyBatch) -> some View {
    let config = batch.config
    let method = store.catalog.first { $0.kind == config.kind }
    return Group {
      group(localized("Study parameters"), icon: "slider.horizontal.3") {
        row(
          localized("Generated"),
          timestamp(batch.created))
        row(localized("Method"), method.map { localized($0.title) } ?? config.kind)
        row(method.map { localized($0.countLabel) } ?? localized("Count"), config.count.formatted())
        if method?.precision == true { row(localized("Output decimals"), String(config.decimals)) }
        ForEach(method?.fields.filter { $0.visible(in: config.args) } ?? []) { field in
          row(field.displayLabel, field.formatted(in: config.args))
        }
        Text(localized(batch.layout.description)).smallCaption()
      }
      if !store.tableMeans.isEmpty {
        group(localized("Means calculated from the table"), icon: "chart.bar.xaxis") {
          ForEach(store.tableMeans.indices, id: \.self) { i in
            let metric = store.tableMeans[i].localizedMean
            row(metric.label, metric.value)
          }
          Text(
            localized(
              "Calculated locally from the displayed columns. Each observation has equal weight. The ≈ symbol marks rounding to 15 decimal places."
            )
          ).smallCaption()
        }
      }
      group(localized("Saved study summary"), icon: "tablecells") {
        ForEach(batch.summary.indices, id: \.self) { i in
          let metric = batch.displayMetric(at: i)
          row(metric.label, metric.value)
        }
        Text(
          localized(
            "The saved table is checked against its study design. Summary measures alone cannot establish source randomness."
          )
        ).smallCaption()
      }
    }
  }

  private func parameters(_ config: Config) -> String {
    switch config.distribution {
    case .uniform:
      config.radius.isEmpty
        ? localizedFormat("Min %@  ·  Max %@", config.lower, config.upper)
        : localizedFormat("Center %@  ±  %@", config.mean, config.radius)
    case .normal: localizedFormat("Mean %@  ·  SD %@", config.mean, config.sd)
    case .poisson: localizedFormat("Mean count %@", config.mean)
    case .exponential: localizedFormat("Mean waiting time %@", config.mean)
    case .binomial:
      localizedFormat("Trials %lld  ·  Probability %@", config.trials, config.probability)
    }
  }

  private func group<Content: View>(
    _ title: String, icon: String, @ViewBuilder content: () -> Content
  ) -> some View {
    VStack(alignment: .leading, spacing: 10) {
      Label(title, systemImage: icon)
        .font(.system(size: 15, weight: .semibold))
        .foregroundStyle(Palette.teal)
        .padding(.bottom, 3)
      content()
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .padding(16).paper(12)
  }

  private func row(_ title: String, _ value: String) -> some View {
    HStack(alignment: .firstTextBaseline, spacing: 15) {
      Text(title).foregroundStyle(.secondary)
      Spacer(minLength: 0)
      Text(value).multilineTextAlignment(.trailing).monospacedDigit()
        .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    }
    .font(.system(size: 13))
  }

  private var channelTable: some View {
    Grid(alignment: .trailing, horizontalSpacing: 12, verticalSpacing: 8) {
      GridRow {
        Text(localized("Channel")).gridColumnAlignment(.leading).frame(
          maxWidth: .infinity, alignment: .leading)
        Text(localized("Samples"))
        Text(localized("Changes"))
        Text(localized("Levels"))
        Text(localized("Status"))
      }
      .foregroundStyle(.secondary)
      ForEach(receipt.channels) { channel in
        GridRow {
          Text(channel.name)
          Text(channel.samples.formatted())
          Text(channel.changes.formatted())
          Text(channel.levels.formatted())
          Text(channel.included ? localized("Included") : localized("Skipped"))
            .foregroundStyle(channel.included ? Palette.teal : Color.secondary)
        }
      }
    }
    .font(.callout).monospacedDigit()
  }

  private var sensorTable: some View {
    Grid(alignment: .trailing, horizontalSpacing: 14, verticalSpacing: 8) {
      GridRow {
        Text(localized("Raw difference")).gridColumnAlignment(.leading).frame(
          maxWidth: .infinity, alignment: .leading)
        Text(localized("Peak share"))
        Text(localized("Longest run"))
      }
      .foregroundStyle(.secondary)
      ForEach(receipt.sensors) { sensor in
        GridRow {
          Text(sensor.id == "camera" ? localized("Camera") : localized("Microphone"))
          Text(Display.probability(Double(sensor.worstSymbolPpm) / 1_000_000))
          Text(sensor.longestIdentical.formatted())
        }
      }
    }
    .font(.callout).monospacedDigit()
  }

  private func bitHealth(_ heading: String, _ health: Health) -> some View {
    VStack(alignment: .leading, spacing: 9) {
      Text(heading).font(.system(size: 13, weight: .medium))
      row(
        localized("Fraction of one bits"),
        Display.probability(Double(health.ones) / Double(max(1, health.bits))))
      row(localized("Longest identical run"), localizedFormat("%lld bits", health.longestRun))
    }
  }

  private func digest(_ title: String, _ content: String) -> some View {
    VStack(alignment: .leading, spacing: 5) {
      HStack {
        Text(title).font(.callout).foregroundStyle(.secondary)
        Spacer()
        Button {
          store.copy(content, localizedFormat("Copied %@", title))
        } label: {
          Image(systemName: "doc.on.doc")
        }
        .buttonStyle(.plain).help(localizedFormat("Copy %@", title)).accessibilityLabel(
          localizedFormat("Copy %@", title))
      }
      Text(content).font(.system(size: 12, design: .monospaced)).textSelection(.enabled)
        .fixedSize(horizontal: false, vertical: true)
    }
  }
}

struct AboutGenerator: View {
  @Environment(\.dismiss) private var dismiss

  var body: some View {
    VStack(alignment: .leading, spacing: 14) {
      Text(localized("True Random Number Generator")).font(.system(size: 20, weight: .semibold))
      Divider()
      ScrollView {
        VStack(alignment: .leading, spacing: 17) {
          section(localized("Choose a task"), "square.grid.2x2") {
            Text(
              localized(
                "Choose Basic samples for five common distributions or Distributions for additional laws. Use Random means to draw a mean parameter per group or observation, Study design for sampling and assignment, and Multivariate for vectors and matrices."
              )
            )
          }
          section(localized("Physical inputs"), "waveform") {
            Text(
              localized(
                "Generation defaults to the built-in camera and microphone. The app excludes virtual devices and processes raw media in memory. Local timings supplement the primary input. The two online modes rely on the external provider’s hardware claim. Hybrid mode requires both inputs."
              )
            )
          }
          section(localized("Means and limits"), "chart.bar.xaxis") {
            Text(
              localized(
                "Standard deviation describes spread before rounding. A hard limit restricts individual grid values. The bounded normal law rounds first and keeps values inside the bounds. This can shift the expected value. A shared random mean or a sample mean constraint can make values dependent."
              )
            )
          }
          section(localized("What checks tell you"), "checkmark.circle") {
            Text(
              localized(
                "Health checks can catch some failures. Passing them cannot prove randomness. Available entropy depends on the hardware, environment and processing. This app has no entropy-source certification."
              )
            )
          }
          section(localized("Export and verify"), "doc.on.doc") {
            Text(
              localized(
                "CSV and TXT contain the data. Research tables include headers and use tabs in TXT files. Use de-identified codes only. JSON also saves parameters and a verification record. Verify JSON checks consistency without opening the camera or microphone."
              )
            )
          }
        }
        .padding(.trailing, 10)
      }
      HStack {
        Spacer()
        Button(localized("Done")) { dismiss() }.keyboardShortcut(.defaultAction)
      }
    }
    .padding(24)
    .frame(width: 545, height: 532)
    .background(Palette.paper)
    .tint(Palette.teal)
  }

  private func section<Content: View>(
    _ title: String, _ icon: String, @ViewBuilder content: () -> Content
  ) -> some View {
    VStack(alignment: .leading, spacing: 6) {
      Label(title, systemImage: icon).foregroundStyle(Palette.teal)
        .font(.system(size: 14, weight: .semibold))
      Group { content() }
        .font(.system(size: 13)).lineSpacing(2).foregroundStyle(.secondary)
        .fixedSize(horizontal: false, vertical: true)
    }
  }
}
