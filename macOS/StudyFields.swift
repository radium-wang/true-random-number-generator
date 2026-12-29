import SwiftUI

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
    }
    .padding(.horizontal, 14).padding(.vertical, 8)
    .background(Palette.paper)
  }
}

@MainActor
struct StudyFields: View {
  @ObservedObject var store: GeneratorStore

  var body: some View {
    if let entry = store.entry {
      VStack(alignment: .leading, spacing: 11) {
        if store.entries.count > 1 {
          methodPicker(entry)
          Divider()
        }
        compactInput(entry.countLabel, $store.study.count)
        if entry.precision {
          HStack {
            Text("Output decimals").font(.callout.weight(.medium))
            Spacer()
            if store.study.countResponse {
              Label("0 · Integer", systemImage: "lock.fill").font(.callout).foregroundStyle(
                .secondary)
            } else {
              Picker("Output decimals", selection: $store.study.decimals) {
                ForEach(0...9, id: \.self) { Text("\($0)").tag($0) }
              }
              .labelsHidden().pickerStyle(.menu).frame(minWidth: 76, alignment: .trailing)
            }
          }
        }
        ForEach(entry.fields.filter { $0.visible(in: store.study.args) }) { field in
          if entry.kind == "random_mean" && (field.key == "scope" || field.key == "response") {
            Divider()
          }
          editor(field, entry: entry)
        }
      }
    } else if store.catalogError != nil {
      Button("Reload methods") { store.loadCatalog() }
    } else {
      ProgressView("Loading methods").controlSize(.small)
    }
  }

  private func methodPicker(_ entry: StudyEntry) -> some View {
    VStack(alignment: .leading, spacing: 6) {
      Text("Method").font(.system(size: 13, weight: .semibold))
      Menu {
        ForEach(store.entries) { item in
          Button {
            store.selectMethod(item.kind)
          } label: {
            if item.kind == entry.kind {
              Label(item.title, systemImage: "checkmark")
            } else {
              Text(item.title)
            }
          }
        }
      } label: {
        Text(entry.title).frame(maxWidth: .infinity, alignment: .leading)
      }
      .controlSize(.large)
      .accessibilityLabel("Research method")
      .accessibilityValue(entry.title)
    }
  }

  private func compactInput(_ label: String, _ value: Binding<String>, prompt: String = "")
    -> some View
  {
    HStack(spacing: 9) {
      Text(label).font(.callout.weight(.medium))
        .fixedSize(horizontal: false, vertical: true)
      Spacer(minLength: 0)
      TextField(prompt, text: value)
        .accessibilityLabel(label)
        .multilineTextAlignment(.trailing)
        .font(.system(size: 13, weight: .medium).monospacedDigit())
        .textFieldStyle(.roundedBorder)
        .frame(width: 105)
    }
  }

  private func binding(_ field: StudyField, entry: StudyEntry) -> Binding<String> {
    Binding(
      get: { store.study.args[field.key] ?? field.initial },
      set: { newValue in
        guard store.study.kind == entry.kind else { return }
        var draft = store.study
        draft.set(field, value: newValue, entry: entry)
        store.study = draft
      })
  }

  private func editor(_ field: StudyField, entry: StudyEntry) -> some View {
    let value = binding(field, entry: entry)
    return VStack(alignment: .leading, spacing: 5) {
      switch field.style {
      case "choice":
        HStack {
          Text(field.label).font(.callout.weight(.medium))
            .fixedSize(horizontal: false, vertical: true)
          Spacer(minLength: 0)
          Picker(field.label, selection: value) {
            ForEach(field.choices) { choice in Text(choice.label).tag(choice.key) }
          }
          .labelsHidden().pickerStyle(.menu)
        }
      case "toggle":
        Toggle(
          field.label,
          isOn: Binding(
            get: { value.wrappedValue == "true" },
            set: { value.wrappedValue = $0 ? "true" : "false" }
          )
        ).toggleStyle(.switch).controlSize(.small)
      case "lines":
        Text(field.label).font(.callout.weight(.medium))
        TextEditor(text: value)
          .font(.system(size: 13, design: .monospaced))
          .autocorrectionDisabled()
          .scrollContentBackground(.hidden)
          .padding(.vertical, 6).padding(.horizontal, 3)
          .frame(height: 78)
          .background(Palette.inset, in: RoundedRectangle(cornerRadius: 7))
          .overlay {
            RoundedRectangle(cornerRadius: 7).strokeBorder(Palette.line).allowsHitTesting(false)
          }
          .accessibilityLabel(field.label)
      case "number":
        compactInput(field.label, value, prompt: field.initial.isEmpty ? "Optional" : "")
      default:
        NumericField(field.label, value)
      }
      if !field.hint.isEmpty
        && (entry.kind != "random_mean" || field.key == "tolerance" || field.key == "mean_sd")
      {
        Text(field.hint).smallCaption()
      }
    }
    .help(field.hint.isEmpty ? field.label : field.hint)
  }
}
