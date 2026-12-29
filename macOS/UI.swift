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
      "Best for small batches. About 11 seconds per block. Only the built-in mic is used. Audio stays in memory."
    case .camera: "Built-in camera only. Virtual cameras are excluded. Frames stay in memory."
    case .local:
      "Built-in devices only. Virtual devices are excluded. Audio and frames stay in memory."
    case .hybrid:
      "Requires both built-in sensors and lfdr.de. Local data stays on this Mac and is combined with remote bytes using XOR."
    case .rdseed:
      "Requires a compatible x86-64 processor. A virtual machine can emulate the instruction."
    case .quantum:
      "Requests random bytes from lfdr.de. The hardware claim relies on the provider. The camera and microphone stay off."
    }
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
            Label(note, systemImage: "checkmark.circle.fill")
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
        Text(store.mode == .basic ? "Distribution preview" : "Study preview").font(
          .system(size: 21, weight: .semibold))
      } else {
        Picker("View", selection: $store.tab) {
          Text("Preview").tag(WorkspaceTab.preview)
          Text(store.imported ? "Imported" : (store.edited ? "Previous results" : "Results"))
            .tag(WorkspaceTab.result)
        }
        .labelsHidden().pickerStyle(.segmented)
        .controlSize(.large).frame(width: 255, alignment: .leading)
      }
      Spacer()
      Button {
        store.importFile()
      } label: {
        Label("Verify JSON", systemImage: "doc.badge.checkmark")
      }
      .help("Open and verify a saved JSON batch  ⌘O")
      .disabled(store.busy)
      Button {
        store.showAbout = true
      } label: {
        Image(systemName: "questionmark.circle").font(.system(size: 17))
      }
      .buttonStyle(.plain)
      .foregroundStyle(.secondary)
      .help("How sampling and verification work")
      .accessibilityLabel("How sampling and verification work")
    }
    .frame(height: 32)
  }

  @ViewBuilder private var notices: some View {
    if let message = store.progress {
      HStack(spacing: 10) {
        ProgressView().controlSize(.small)
        Text(message).font(.callout.weight(.medium))
        Spacer()
        if store.viewingResult {
          Text("Previous batch below").font(.caption).foregroundStyle(.secondary)
        }
      }
      .padding(12)
      .background(Palette.teal.opacity(0.08), in: RoundedRectangle(cornerRadius: 10))
    } else if let message = store.issue {
      HStack(alignment: .top, spacing: 10) {
        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Palette.caution)
        Text(message).font(.callout).textSelection(.enabled)
          .frame(maxWidth: .infinity, alignment: .leading)
          .fixedSize(horizontal: false, vertical: true)
        Button {
          store.dismissIssue()
        } label: {
          Image(systemName: "xmark")
        }
        .buttonStyle(.plain).accessibilityLabel("Dismiss")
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
        Label("Parameters", systemImage: "slider.horizontal.3")
          .font(.system(size: 17, weight: .semibold))
        Spacer()
        Button("Reset") { store.reset() }
          .buttonStyle(.plain)
          .foregroundStyle(Palette.teal)
          .disabled(store.busy || !store.canReset)
          .help("Reset this method and the source. Keep the last results.")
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
          Label(invalid, systemImage: "exclamationmark.circle.fill")
            .font(.callout).foregroundStyle(Palette.caution)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        if store.busy {
          Button(action: store.cancel) {
            Label("Stop", systemImage: "stop.fill").frame(maxWidth: .infinity)
          }
          .buttonStyle(PrimaryButton(stopping: true))
          .keyboardShortcut(.cancelAction)
        } else {
          Button(action: store.generate) {
            HStack {
              Label(
                store.settings.source.online ? "Generate online" : "Generate",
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
          heading("Distribution")
          Spacer()
          Picker("Distribution", selection: $store.settings.distribution) {
            ForEach(Distribution.allCases) { Text($0.name).tag($0) }
          }
          .labelsHidden().pickerStyle(.menu).controlSize(.large)
        }
        Text(store.settings.distribution.detail).smallCaption()
      }
      distributionFields
      HStack(alignment: .top, spacing: 12) {
        NumericField("Sample size", $store.settings.count).help("1 to 100,000")
        VStack(alignment: .leading, spacing: 6) {
          Text("Decimals").font(.callout.weight(.medium))
          if store.settings.distribution.discrete {
            Label("Integers only", systemImage: "lock.fill")
              .font(.callout).foregroundStyle(.secondary)
              .frame(maxWidth: .infinity, minHeight: 31)
              .background(Palette.inset, in: RoundedRectangle(cornerRadius: 7))
          } else {
            Picker("Decimals", selection: $store.settings.decimals) {
              ForEach(0...9, id: \.self) { i in
                Text(i == 0 ? "0  ·  Integer" : "\(i)").tag(i)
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
        Text("Range").font(.callout.weight(.medium))
        Spacer()
        Picker("Range mode", selection: $store.settings.bounds) {
          Text("Bounds").tag(BoundsMode.ends)
          Text("Center ±").tag(BoundsMode.centered)
        }
        .labelsHidden().pickerStyle(.segmented)
      }
      if store.settings.bounds == .ends {
        HStack(spacing: 12) {
          NumericField("Minimum", $store.settings.lower)
          NumericField("Maximum", $store.settings.upper)
        }
      } else {
        HStack(spacing: 12) {
          NumericField("Center", $store.settings.uniformMean)
          NumericField("Half-width ±", $store.settings.uniformRadius)
        }
      }
    case .normal:
      HStack(spacing: 12) {
        NumericField("Mean μ", $store.settings.normalMean)
        NumericField("Std. dev. σ", $store.settings.normalSD)
      }
    case .poisson:
      NumericField("Mean count λ", $store.settings.poissonMean)
    case .exponential:
      NumericField("Mean waiting time", $store.settings.exponentialMean)
    case .binomial:
      HStack(spacing: 12) {
        NumericField("Trials n", $store.settings.binomialTrials)
        NumericField("Success rate p", $store.settings.binomialP).help(
          "Greater than 0 and less than 1")
      }
    }
  }

  private var constraints: some View {
    VStack(alignment: .leading, spacing: 8) {
      if store.settings.distribution != .uniform {
        toggle("Limit individual values", $store.settings.applyRadius)
        if store.settings.applyRadius {
          NumericField("Max. deviation from target ±", $store.settings.radius)
          Text("Truncation changes the probabilities and can shift the expected value.")
            .smallCaption()
        }
      }
      toggle("Constrain the sample mean", $store.settings.applyTolerance)
      if store.settings.applyTolerance {
        NumericField("Mean tolerance ±", $store.settings.tolerance)
        Text("Zero requires an exact mean. Tight limits can cause dependence or prevent a draw.")
          .smallCaption()
      } else {
        Text("Allow natural variation in the sample mean.").smallCaption()
      }
    }
  }

  private var sources: some View {
    VStack(alignment: .leading, spacing: 7) {
      HStack {
        VStack(alignment: .leading, spacing: 3) {
          heading("Source")
          Label(
            store.settings.source.online ? "Online" : "Offline",
            systemImage: store.settings.source.online ? "network" : "lock.fill"
          )
          .font(.caption.weight(.medium))
          .foregroundStyle(store.settings.source.online ? Palette.caution : Palette.teal)
        }
        Spacer()
        Picker("Source", selection: $store.settings.source) {
          ForEach(Origin.allCases) { origin in
            Text(origin.name).tag(origin)
          }
        }
        .labelsHidden().pickerStyle(.menu).controlSize(.large)
      }
      Text(store.settings.source.caption).smallCaption()
      toggle("Include local timing", $store.settings.timing)
        .help("Mix in CPU, memory and cached read timings.")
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
