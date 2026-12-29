import AVFoundation
import CoreAudio
import Foundation

struct Problem: LocalizedError {
  let message: String
  init(_ message: String) { self.message = message }
  var errorDescription: String? { message }
}

enum PhysicalAccess {
  static func device(_ video: Bool) throws -> AVCaptureDevice {
    let media: AVMediaType = video ? .video : .audio
    let kind: AVCaptureDevice.DeviceType = video ? .builtInWideAngleCamera : .microphone
    let discovery = AVCaptureDevice.DiscoverySession(
      deviceTypes: [kind], mediaType: media, position: .unspecified)
    guard
      let device = discovery.devices.first(where: {
        $0.isConnected && $0.transportType == kAudioDeviceTransportTypeBuiltIn
      })
    else {
      throw Problem(
        video
          ? "No built-in camera found. Virtual cameras are excluded."
          : "No built-in microphone found. Virtual audio devices are excluded.")
    }
    return device
  }
  static func authorize(_ video: Bool) async throws {
    try Task.checkCancellation()
    _ = try device(video)
    let media: AVMediaType = video ? .video : .audio
    let label = video ? "camera" : "microphone"
    var allowed = AVCaptureDevice.authorizationStatus(for: media) == .authorized
    if AVCaptureDevice.authorizationStatus(for: media) == .notDetermined {
      allowed = await AVCaptureDevice.requestAccess(for: media)
    }
    guard allowed else {
      throw Problem(
        "Allow access to the built-in \(label) in System Settings under Privacy & Security, or choose another source."
      )
    }
    try Task.checkCancellation()
  }
}
