import AppKit
import SwiftUI

enum Palette {
  private static func adaptive(_ light: Int, _ dark: Int) -> Color {
    Color(
      nsColor: NSColor(name: nil) { appearance in
        let value = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? dark : light
        return NSColor(
          srgbRed: CGFloat((value >> 16) & 255) / 255,
          green: CGFloat((value >> 8) & 255) / 255,
          blue: CGFloat(value & 255) / 255,
          alpha: 1
        )
      })
  }

  static let canvas = adaptive(0xF4F7F8, 0x161A1E)
  static let paper = adaptive(0xFFFFFF, 0x21272B)
  static let inset = adaptive(0xF3F6F7, 0x181E21)
  static let teal = adaptive(0x007769, 0x64DECB)
  static let bright = adaptive(0x15B3A3, 0x5BDECA)
  static let bar = adaptive(0x008C82, 0x26AB9B)
  static let caution = adaptive(0x9A5500, 0xFFD088)
  static let line = Color.primary.opacity(0.09)
}

extension View {
  func paper(_ radius: CGFloat = 15) -> some View {
    self.background(Palette.paper, in: RoundedRectangle(cornerRadius: radius))
      .overlay { RoundedRectangle(cornerRadius: radius).strokeBorder(Palette.line) }
  }

  func smallCaption() -> some View {
    self.font(.system(size: 12))
      .foregroundStyle(.secondary)
      .lineSpacing(2)
      .fixedSize(horizontal: false, vertical: true)
  }
}

extension Origin {
  var icon: String {
    switch self {
    case .local: "waveform.circle.fill"
    case .camera: "video.fill"
    case .microphone: "mic.fill"
    case .hybrid: "point.3.connected.trianglepath.dotted"
    case .quantum: "network"
    case .rdseed: "cpu"
    }
  }

  var caption: String {
    switch self {
    case .microphone:
      localized(
        "Best for small batches. About 11 seconds per block. Only the built-in mic is used. Audio stays in memory."
      )
    case .camera:
      localized("Built-in camera only. Virtual cameras are excluded. Frames stay in memory.")
    case .local:
      localized(
        "Built-in devices only. Virtual devices are excluded. Audio and frames stay in memory.")
    case .hybrid:
      localized(
        "Requires both built-in sensors and lfdr.de. Local data stays on this Mac and is combined with remote bytes using XOR."
      )
    case .rdseed:
      localized(
        "Requires a compatible x86-64 processor. A virtual machine can emulate the instruction.")
    case .quantum:
      localized(
        "Requests random bytes from lfdr.de. The hardware claim relies on the provider. The camera and microphone stay off."
      )
    }
  }
}

@MainActor
struct WorkModeBar: View {
  @ObservedObject var store: GeneratorStore
  @State private var hovered: WorkMode?

  var body: some View {
    HStack(spacing: 7) {
      ForEach(WorkMode.allCases) { mode in
        let selected = mode == store.mode
        Button {
          store.select(mode)
        } label: {
          HStack(spacing: 7) {
            Image(systemName: mode.icon).font(.system(size: 14, weight: .medium))
            Text(mode.title).font(.system(size: 13, weight: selected ? .semibold : .medium))
              .lineLimit(1).minimumScaleFactor(0.85)
          }
          .frame(maxWidth: .infinity, minHeight: 36)
          .foregroundStyle(selected ? Palette.teal : Color.primary)
          .background(
            selected ? Palette.teal.opacity(0.11) : hovered == mode ? Palette.inset : Color.clear,
            in: RoundedRectangle(cornerRadius: 9)
          )
          .contentShape(RoundedRectangle(cornerRadius: 9))
        }
        .buttonStyle(.plain)
        .onHover { isInside in
          if isInside { hovered = mode } else if hovered == mode { hovered = nil }
        }
        .disabled(store.busy)
        .accessibilityAddTraits(selected ? .isSelected : [])
      }
      LanguagePicker(store: store)
    }
    .padding(.horizontal, 14).padding(.vertical, 8)
    .background(Palette.paper)
  }
}

@MainActor
struct Workspace: View {
  @ObservedObject var store: GeneratorStore

  var body: some View {
    VStack(spacing: 0) {
      WorkModeBar(store: store)
      Divider()
      HStack(spacing: 0) {
        Sidebar(store: store)
          .frame(width: 324)
          .background(Palette.paper)
        Rectangle().fill(Palette.line).frame(width: 1)
        VStack(spacing: 14) {
          header
          notices
          if let output = store.output, store.viewingResult {
            switch output {
            case .values(let shot): BatchPanel(store: store, shot: shot).id(shot.id)
            case .study(let shot): StudyResults(store: store, shot: shot).id(shot.id)
            }
          } else {
            PreviewPanel(store: store)
          }
        }
        .padding(.horizontal, 22)
        .padding(.vertical, 18)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Palette.canvas)
        .overlay(alignment: .bottom) {
          if let note = store.note {
            Label(localized(note), systemImage: "checkmark.circle.fill")
              .font(.callout.weight(.medium))
              .lineLimit(2)
              .padding(.horizontal, 16)
              .padding(.vertical, 9)
              .background(.regularMaterial, in: Capsule())
              .overlay { Capsule().strokeBorder(Palette.line) }
              .shadow(color: .black.opacity(0.08), radius: 6, y: 2)
              .padding(.bottom, 24)
              .allowsHitTesting(false)
              .transition(.opacity)
          }
        }
        .animation(.easeOut(duration: 0.12), value: store.note)
      }
    }
    .background(Palette.paper)
    .sheet(isPresented: $store.showDetails) {
      if let output = store.output { BatchDetails(store: store, output: output) }
    }
    .sheet(isPresented: $store.showAbout) { AboutGenerator() }
  }

  private var header: some View {
    HStack(spacing: 10) {
      if store.output == nil {
        Text(store.mode == .basic ? localized("Distribution preview") : localized("Study preview"))
          .font(
            .system(size: 21, weight: .semibold))
      } else {
        Picker(localized("View"), selection: $store.tab) {
          Text(localized("Preview")).tag(WorkspaceTab.preview)
          Text(
            store.imported
              ? localized("Imported")
              : (store.edited ? localized("Previous results") : localized("Results"))
          )
          .tag(WorkspaceTab.result)
        }
        .labelsHidden().pickerStyle(.segmented)
        .controlSize(.large).frame(width: 255, alignment: .leading)
      }
      Spacer()
      Button {
        store.importFile()
      } label: {
        Label(localized("Verify JSON"), systemImage: "doc.badge.checkmark")
      }
      .help(localized("Open and verify a saved JSON batch  ⌘O"))
      .disabled(store.busy)
      Button {
        store.showAbout = true
      } label: {
        Image(systemName: "questionmark.circle").font(.system(size: 17))
      }
      .buttonStyle(.plain)
      .foregroundStyle(.secondary)
      .help(localized("How sampling and verification work"))
      .accessibilityLabel(localized("How sampling and verification work"))
    }
    .frame(height: 32)
  }

  @ViewBuilder private var notices: some View {
    if let message = store.progress {
      HStack(spacing: 10) {
        ProgressView().controlSize(.small)
        Text(localized(message)).font(.callout.weight(.medium))
        Spacer()
        if store.viewingResult {
          Text(localized("Previous batch below")).font(.caption).foregroundStyle(.secondary)
        }
      }
      .padding(12)
      .background(Palette.teal.opacity(0.08), in: RoundedRectangle(cornerRadius: 10))
    } else if let message = store.issue {
      HStack(alignment: .top, spacing: 10) {
        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Palette.caution)
        Text(localized(message)).font(.callout).textSelection(.enabled)
          .frame(maxWidth: .infinity, alignment: .leading)
          .fixedSize(horizontal: false, vertical: true)
        Button {
          store.dismissIssue()
        } label: {
          Image(systemName: "xmark")
        }
        .buttonStyle(.plain).accessibilityLabel(localized("Dismiss"))
      }
      .padding(12)
      .background(Color.orange.opacity(0.11), in: RoundedRectangle(cornerRadius: 10))
    }
  }
}

@MainActor
private struct Sidebar: View {
  @ObservedObject var store: GeneratorStore

  var body: some View {
    VStack(spacing: 0) {
      HStack {
        Label(localized("Parameters"), systemImage: "slider.horizontal.3")
          .font(.system(size: 17, weight: .semibold))
        Spacer()
        Button(localized("Reset")) { store.reset() }
          .buttonStyle(.plain)
          .foregroundStyle(Palette.teal)
          .disabled(store.busy || !store.canReset)
          .help(localized("Reset this method and the source. Keep the last results."))
      }
      .padding(.horizontal, 20).frame(height: 54)
      Divider()
      ScrollView {
        VStack(alignment: .leading, spacing: 11) {
          if store.mode == .basic {
            parameters
            Divider()
            constraints
          } else {
            StudyFields(store: store)
          }
          Divider()
          sources
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 11)
        .disabled(store.busy)
      }
      .id(store.mode)
      Divider()
      VStack(spacing: 11) {
        if let invalid = store.invalid {
          Label(localized(invalid), systemImage: "exclamationmark.circle.fill")
            .font(.callout).foregroundStyle(Palette.caution)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        if store.busy {
          Button(action: store.cancel) {
            Label(localized("Stop"), systemImage: "stop.fill").frame(maxWidth: .infinity)
          }
          .buttonStyle(PrimaryButton(stopping: true))
          .keyboardShortcut(.cancelAction)
        } else {
          Button(action: store.generate) {
            HStack {
              Label(
                store.settings.source.online ? localized("Generate online") : localized("Generate"),
                systemImage: store.settings.source.online ? "network" : "waveform")
              Spacer()
              Text("⌘ ↩").font(.system(size: 13, weight: .medium))
                .foregroundStyle(.white.opacity(0.85))
            }
          }
          .buttonStyle(PrimaryButton())
          .keyboardShortcut(.return, modifiers: .command)
          .disabled(!store.canGenerate)
        }
      }
      .padding(.horizontal, 20).padding(.vertical, 16)
    }
  }

  private var parameters: some View {
    VStack(alignment: .leading, spacing: 10) {
      VStack(alignment: .leading, spacing: 6) {
        HStack {
          heading(localized("Distribution"))
          Spacer()
          Picker(localized("Distribution"), selection: $store.settings.distribution) {
            ForEach(Distribution.allCases) { Text($0.name).tag($0) }
          }
          .labelsHidden().pickerStyle(.menu).controlSize(.large)
        }
        Text(localized(store.settings.distribution.detail)).smallCaption()
      }
      distributionFields
      HStack(alignment: .top, spacing: 12) {
        NumericField(localized("Sample size"), $store.settings.count).help(
          localized("1 to 100,000"))
        VStack(alignment: .leading, spacing: 6) {
          Text(localized("Decimals")).font(.callout.weight(.medium))
          if store.settings.distribution.discrete {
            Label(localized("Integers only"), systemImage: "lock.fill")
              .font(.callout).foregroundStyle(.secondary)
              .frame(maxWidth: .infinity, minHeight: 31)
              .background(Palette.inset, in: RoundedRectangle(cornerRadius: 7))
          } else {
            Picker(localized("Decimals"), selection: $store.settings.decimals) {
              ForEach(0...9, id: \.self) { i in
                Text(i == 0 ? localized("0  ·  Integer") : String(i)).tag(i)
              }
            }
            .labelsHidden().pickerStyle(.menu).controlSize(.large)
            .frame(maxWidth: .infinity, minHeight: 31)
          }
        }
        .frame(maxWidth: .infinity)
      }
    }
  }

  @ViewBuilder private var distributionFields: some View {
    switch store.settings.distribution {
    case .uniform:
      HStack {
        Text(localized("Range")).font(.callout.weight(.medium))
        Spacer()
        Picker(localized("Range mode"), selection: $store.settings.bounds) {
          Text(localized("Bounds")).tag(BoundsMode.ends)
          Text(localized("Center ±")).tag(BoundsMode.centered)
        }
        .labelsHidden().pickerStyle(.segmented)
      }
      if store.settings.bounds == .ends {
        HStack(spacing: 12) {
          NumericField(localized("Minimum"), $store.settings.lower)
          NumericField(localized("Maximum"), $store.settings.upper)
        }
      } else {
        HStack(spacing: 12) {
          NumericField(localized("Center"), $store.settings.uniformMean)
          NumericField(localized("Half-width ±"), $store.settings.uniformRadius)
        }
      }
    case .normal:
      HStack(spacing: 12) {
        NumericField(localized("Mean μ"), $store.settings.normalMean)
        NumericField(localized("Std. dev. σ"), $store.settings.normalSD)
      }
    case .poisson:
      NumericField(localized("Mean count λ"), $store.settings.poissonMean)
    case .exponential:
      NumericField(localized("Mean waiting time"), $store.settings.exponentialMean)
    case .binomial:
      HStack(spacing: 12) {
        NumericField(localized("Trials n"), $store.settings.binomialTrials)
        NumericField(localized("Success rate p"), $store.settings.binomialP).help(
          localized("Greater than 0 and less than 1"))
      }
    }
  }

  private var constraints: some View {
    VStack(alignment: .leading, spacing: 8) {
      if store.settings.distribution != .uniform {
        toggle(localized("Limit individual values"), $store.settings.applyRadius)
        if store.settings.applyRadius {
          NumericField(localized("Max. deviation from target ±"), $store.settings.radius)
          Text(localized("Truncation changes the probabilities and can shift the expected value."))
            .smallCaption()
        }
      }
      toggle(localized("Constrain the sample mean"), $store.settings.applyTolerance)
      if store.settings.applyTolerance {
        NumericField(localized("Mean tolerance ±"), $store.settings.tolerance)
        Text(
          localized(
            "Zero requires an exact mean. Tight limits can cause dependence or prevent a draw.")
        )
        .smallCaption()
      } else {
        Text(localized("Allow natural variation in the sample mean.")).smallCaption()
      }
    }
  }

  private var sources: some View {
    VStack(alignment: .leading, spacing: 7) {
      HStack {
        VStack(alignment: .leading, spacing: 3) {
          heading(localized("Source"))
          Label(
            store.settings.source.online ? localized("Online") : localized("Offline"),
            systemImage: store.settings.source.online ? "network" : "lock.fill"
          )
          .font(.caption.weight(.medium))
          .foregroundStyle(store.settings.source.online ? Palette.caution : Palette.teal)
        }
        Spacer()
        Picker(localized("Source"), selection: $store.settings.source) {
          ForEach(Origin.allCases) { origin in
            Text(origin.name).tag(origin)
          }
        }
        .labelsHidden().pickerStyle(.menu).controlSize(.large)
      }
      Text(store.settings.source.caption).smallCaption()
      toggle(localized("Include local timing"), $store.settings.timing)
        .help(localized("Mix in CPU, memory and cached read timings."))
    }
  }

  private func heading(_ text: String) -> some View {
    Text(text).font(.system(size: 13, weight: .semibold))
  }

  private func toggle(_ title: String, _ value: Binding<Bool>) -> some View {
    Toggle(isOn: value) {
      Text(title).font(.system(size: 13, weight: .medium))
        .frame(maxWidth: .infinity, alignment: .leading)
    }
    .toggleStyle(.switch).controlSize(.small)
  }
}

struct NumericField: View {
  let title: String
  @Binding var value: String
  @FocusState private var focused: Bool

  init(_ title: String, _ value: Binding<String>) {
    self.title = title
    _value = value
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 6) {
      Text(title).font(.callout.weight(.medium))
      TextField(title, text: $value)
        .textFieldStyle(.plain)
        .font(.system(size: 14, weight: .medium).monospacedDigit())
        .focused($focused).accessibilityLabel(title)
        .padding(.horizontal, 10)
        .frame(maxWidth: .infinity, minHeight: 31)
        .background(Palette.inset, in: RoundedRectangle(cornerRadius: 7))
        .overlay {
          RoundedRectangle(cornerRadius: 7)
            .strokeBorder(focused ? Palette.teal : Palette.line, lineWidth: focused ? 1.6 : 1)
            .allowsHitTesting(false)
        }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }
}

private struct PrimaryButton: ButtonStyle {
  @Environment(\.isEnabled) private var enabled
  var stopping = false
  func makeBody(configuration: Configuration) -> some View {
    configuration.label
      .font(.system(size: 15, weight: .semibold))
      .foregroundStyle(.white)
      .padding(.horizontal, 16)
      .frame(height: 43)
      .background(
        LinearGradient(
          colors: stopping
            ? [Color(red: 0.74, green: 0.22, blue: 0.18), Color(red: 0.64, green: 0.13, blue: 0.1)]
            : [Color(red: 0.0, green: 0.53, blue: 0.47), Color(red: 0.0, green: 0.42, blue: 0.4)],
          startPoint: .topLeading, endPoint: .bottomTrailing
        ),
        in: RoundedRectangle(cornerRadius: 10)
      )
      .contentShape(RoundedRectangle(cornerRadius: 10))
      .opacity(!enabled ? 0.48 : configuration.isPressed ? 0.77 : 1.0)
  }
}
