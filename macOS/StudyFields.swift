import SwiftUI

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
        compactInput(localized(entry.countLabel), $store.study.count)
        if entry.precision {
          HStack {
            Text(localized("Output decimals")).font(.callout.weight(.medium))
            Spacer()
            if store.study.countResponse {
              Label(localized("0 · Integer"), systemImage: "lock.fill").font(.callout)
                .foregroundStyle(
                  .secondary)
            } else {
              Picker(localized("Output decimals"), selection: $store.study.decimals) {
                ForEach(0...9, id: \.self) { Text(String($0)).tag($0) }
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
      Button(localized("Reload methods")) { store.loadCatalog() }
    } else {
      ProgressView(localized("Loading methods")).controlSize(.small)
    }
  }

  private func methodPicker(_ entry: StudyEntry) -> some View {
    VStack(alignment: .leading, spacing: 6) {
      Text(localized("Method")).font(.system(size: 13, weight: .semibold))
      Menu {
        ForEach(store.entries) { item in
          Button {
            store.selectMethod(item.kind)
          } label: {
            if item.kind == entry.kind {
              Label(localized(item.title), systemImage: "checkmark")
            } else {
              Text(localized(item.title))
            }
          }
        }
      } label: {
        Text(localized(entry.title)).frame(maxWidth: .infinity, alignment: .leading)
      }
      .controlSize(.large)
      .accessibilityLabel(localized("Research method"))
      .accessibilityValue(localized(entry.title))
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
          Text(field.displayLabel).font(.callout.weight(.medium))
            .fixedSize(horizontal: false, vertical: true)
          Spacer(minLength: 0)
          Picker(field.displayLabel, selection: value) {
            ForEach(field.choices) { choice in Text(localized(choice.label)).tag(choice.key) }
          }
          .labelsHidden().pickerStyle(.menu)
        }
      case "toggle":
        Toggle(
          field.displayLabel,
          isOn: Binding(
            get: { value.wrappedValue == "true" },
            set: { value.wrappedValue = $0 ? "true" : "false" }
          )
        ).toggleStyle(.switch).controlSize(.small)
      case "lines":
        Text(field.displayLabel).font(.callout.weight(.medium))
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
          .accessibilityLabel(field.displayLabel)
      case "number":
        compactInput(
          field.displayLabel, value, prompt: field.initial.isEmpty ? localized("Optional") : "")
      default:
        NumericField(field.displayLabel, value)
      }
      if !field.hint.isEmpty
        && (entry.kind != "random_mean" || field.key == "tolerance" || field.key == "mean_sd")
      {
        Text(localized(field.hint)).smallCaption()
      }
    }
    .help(field.hint.isEmpty ? field.displayLabel : localized(field.hint))
  }
}

extension StudyField {
  // The catalog reuses these names for distribution titles and group labels.
  var displayLabel: String {
    switch key {
    case "beta": localized("Beta parameter")
    case "groups": localized("Group count")
    default: localized(label)
    }
  }
}
