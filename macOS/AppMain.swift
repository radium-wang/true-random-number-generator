import AppKit
import SwiftUI

private final class ApplicationDelegate: NSObject, NSApplicationDelegate {
  func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

@main
struct RandomNumberApp: App {
  @NSApplicationDelegateAdaptor(ApplicationDelegate.self) private var delegate
  @StateObject private var store = GeneratorStore()

  var body: some Scene {
    Window("True Random Number Generator", id: "main") {
      Workspace(store: store)
        .frame(minWidth: 950, minHeight: 610)
        .tint(Palette.teal)
        .onAppear { store.start() }
        .onDisappear { store.shutDown() }
        .onReceive(
          NotificationCenter.default.publisher(for: NSApplication.willTerminateNotification)
        ) { _ in
          store.shutDown()
        }
    }
    .windowResizability(.contentMinSize)
    .defaultSize(width: 1140, height: 780)
    .commands {
      CommandGroup(replacing: .newItem) {
        Button("Open and Verify Batch…") { store.importFile() }
          .keyboardShortcut("o")
          .disabled(store.busy || store.showDetails || store.showAbout)
        Menu("Export Current Batch") {
          ForEach(ExportKind.allCases) { kind in
            Button(kind.title + "…") { store.export(kind) }
          }
        }
        .disabled(!store.viewingResult || store.busy || store.showDetails || store.showAbout)
      }
      CommandGroup(replacing: .help) {
        Button("Generator Help") { store.showAbout = true }
          .disabled(store.showDetails || store.showAbout)
      }
    }
  }
}
