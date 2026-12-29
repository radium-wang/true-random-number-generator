import AVFoundation
import CoreMedia
import Darwin
import Foundation

// No file or network output. Only the required temporal differences are
// passed to the Rust process over its pipe, after capture has stopped.
private final class Capture: NSObject, AVCaptureAudioDataOutputSampleBufferDelegate,
  AVCaptureVideoDataOutputSampleBufferDelegate, @unchecked Sendable
{
  let queue = DispatchQueue(label: "trng.capture")
  let ready = DispatchSemaphore(value: 0)
  let audioBytes: Int
  let pixelCount: Int
  private var audio = Data()
  private var video = Data()
  private var baseline = [UInt8]()
  // Allow the built-in microphone to settle. The skip is fixed before
  // capture and independent of the observed signal.
  private var audioWarmup = 12_288
  private var last: Int16?
  private var saturated = 0
  private var repeated = 0
  private var frames = 0
  private var done = false
  private var error: String?

  init(mic: Int, camera: Int) {
    self.audioBytes = mic
    self.pixelCount = camera
    super.init()
    audio.reserveCapacity(mic)
    video.reserveCapacity(camera)
  }
  private func finish(_ message: String? = nil) {
    guard !done else { return }
    error = message
    done = true
    ready.signal()
  }
  func captureOutput(
    _ output: AVCaptureOutput, didOutput sampleBuffer: CMSampleBuffer,
    from connection: AVCaptureConnection
  ) {
    guard !done, CMSampleBufferDataIsReady(sampleBuffer) else { return }
    if output is AVCaptureVideoDataOutput {
      if video.count < pixelCount { pixels(sampleBuffer) }
    } else if audio.count < audioBytes {
      microphones(sampleBuffer)
    }
    if audio.count == audioBytes && video.count == pixelCount {
      finish(saturated > audioBytes / 10 ? "Excessive audio clipping. Capture stopped." : nil)
    }
  }
  private func microphones(_ sample: CMSampleBuffer) {
    guard let fmt = CMSampleBufferGetFormatDescription(sample),
      let info = CMAudioFormatDescriptionGetStreamBasicDescription(fmt)?.pointee,
      info.mBitsPerChannel == 16, info.mFormatID == kAudioFormatLinearPCM,
      (1...32).contains(info.mChannelsPerFrame),
      info.mBytesPerFrame == 2 * info.mChannelsPerFrame,
      info.mFormatFlags & kAudioFormatFlagIsSignedInteger != 0,
      info.mFormatFlags & (kAudioFormatFlagIsBigEndian | kAudioFormatFlagIsNonInterleaved) == 0,
      let block = CMSampleBufferGetDataBuffer(sample)
    else {
      finish("Audio device cannot provide 16-bit PCM.")
      return
    }
    let length = CMBlockBufferGetDataLength(block)
    guard length > 0, length < 2_097_152, length.isMultiple(of: Int(info.mBytesPerFrame)) else {
      finish("Invalid audio length.")
      return
    }
    var values = [Int16](repeating: 0, count: length / 2)
    defer {
      _ = values.withUnsafeMutableBytes { $0.initializeMemory(as: UInt8.self, repeating: 0) }
    }
    let code = values.withUnsafeMutableBytes { bytes in
      CMBlockBufferCopyDataBytes(
        block, atOffset: 0, dataLength: length, destination: bytes.baseAddress!)
    }
    guard code == noErr else {
      finish("Audio capture interrupted.")
      return
    }
    for i in stride(from: 0, to: values.count, by: Int(info.mChannelsPerFrame)) {
      if audioWarmup > 0 {
        audioWarmup -= 1
        continue
      }
      let x = values[i]
      if abs(Int(x)) >= 32760 { saturated += 1 }
      if let a = last {
        last = nil
        let d = x &- a
        repeated = d == 0 ? repeated + 1 : 0
        if repeated >= 1024 {
          finish("Microphone output is constant. Check the mute setting.")
          return
        }
        audio.append(UInt8(truncatingIfNeeded: d))
        audio.append(UInt8(truncatingIfNeeded: d >> 8))
        if audio.count == audioBytes { return }
      } else {
        last = x
      }
    }
  }
  private func pixels(_ sample: CMSampleBuffer) {
    guard let image = CMSampleBufferGetImageBuffer(sample),
      CVPixelBufferGetPixelFormatType(image) == kCVPixelFormatType_32BGRA,
      CVPixelBufferLockBaseAddress(image, .readOnly) == kCVReturnSuccess
    else { return }
    defer { CVPixelBufferUnlockBaseAddress(image, .readOnly) }
    let w = CVPixelBufferGetWidth(image)
    let h = CVPixelBufferGetHeight(image)
    let row = CVPixelBufferGetBytesPerRow(image)
    guard w >= 320, h >= 240, row >= w * 4,
      let base = CVPixelBufferGetBaseAddress(image)?.assumingMemoryBound(to: UInt8.self)
    else { return }
    // Adjacent non-overlapping frame pairs sample green-channel changes.
    frames += 1
    if frames <= 4 { return }
    let use = min(pixelCount - video.count, w * h)
    if baseline.isEmpty {
      baseline = [UInt8](repeating: 0, count: use)
      for i in 0..<use {
        let index = (i * w * h) / use
        baseline[i] = base[(index / w) * row + (index % w) * 4 + 1]
      }
      return
    }
    guard baseline.count == use else {
      finish("Camera resolution changed during capture.")
      return
    }
    var changes = 0
    var delta = [UInt8](repeating: 0, count: use)
    for i in 0..<use {
      let index = (i * w * h) / use
      let d = base[(index / w) * row + (index % w) * 4 + 1] &- baseline[i]
      if d != 0 { changes += 1 }
      delta[i] = d
    }
    _ = baseline.withUnsafeMutableBytes { $0.initializeMemory(as: UInt8.self, repeating: 0) }
    baseline.removeAll(keepingCapacity: false)
    defer { _ = delta.withUnsafeMutableBytes { $0.initializeMemory(as: UInt8.self, repeating: 0) } }
    guard changes >= max(16, use / 200) else {
      finish("Nearly identical frames. Check for a covered or frozen camera.")
      return
    }
    video.append(contentsOf: delta)
  }
  func start() throws {
    let session = AVCaptureSession()
    session.beginConfiguration()
    if pixelCount > 0 {
      if session.canSetSessionPreset(.hd1280x720) { session.sessionPreset = .hd1280x720 }
      let input = try AVCaptureDeviceInput(device: PhysicalAccess.device(true))
      guard session.canAddInput(input) else { throw Problem("Camera is busy or unavailable.") }
      session.addInput(input)
      let output = AVCaptureVideoDataOutput()
      output.alwaysDiscardsLateVideoFrames = true
      output.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA]
      guard session.canAddOutput(output) else { throw Problem("Cannot read the camera.") }
      session.addOutput(output)
      output.setSampleBufferDelegate(self, queue: queue)
    }
    if audioBytes > 0 {
      let input = try AVCaptureDeviceInput(device: PhysicalAccess.device(false))
      guard session.canAddInput(input) else { throw Problem("Microphone is busy or unavailable.") }
      session.addInput(input)
      let output = AVCaptureAudioDataOutput()
      output.audioSettings = [
        AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 16,
        AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false,
        AVLinearPCMIsNonInterleaved: false,
      ]
      guard session.canAddOutput(output) else { throw Problem("Cannot read the microphone.") }
      session.addOutput(output)
      output.setSampleBufferDelegate(self, queue: queue)
    }
    session.commitConfiguration()
    session.startRunning()
    defer {
      session.stopRunning()
      queue.sync {
        _ = baseline.withUnsafeMutableBytes { $0.initializeMemory(as: UInt8.self, repeating: 0) }
        last = nil
        if !done || error != nil {
          audio.resetBytes(in: 0..<audio.count)
          video.resetBytes(in: 0..<video.count)
        }
      }
    }
    let deadline = DispatchTime.now() + .seconds(25)
    repeat {
      if getppid() == 1 { throw CancellationError() }
      if ready.wait(timeout: .now() + .milliseconds(80)) == .success { return }
    } while DispatchTime.now() < deadline
    throw Problem("Capture timed out before the built-in sensors returned enough data.")
  }
  func deliver() throws {
    try queue.sync {
      defer {
        video.resetBytes(in: 0..<video.count)
        audio.resetBytes(in: 0..<audio.count)
        last = nil
      }
      if let error { throw Problem(error) }
      guard done && video.count == pixelCount && audio.count == audioBytes else {
        throw Problem("Sensor data length does not match the request.")
      }
      try FileHandle.standardOutput.write(contentsOf: video)
      try FileHandle.standardOutput.write(contentsOf: audio)
    }
  }
}
@main struct SensorMain {
  static func main() async {
    do {
      var stream = stat()
      let args = CommandLine.arguments
      guard fstat(STDOUT_FILENO, &stream) == 0, (stream.st_mode & S_IFMT) == S_IFIFO,
        args.count == 3, let video = Int(args[1]), let audio = Int(args[2]),
        (0...33_554_432).contains(video), (0...524_288).contains(audio), audio.isMultiple(of: 2),
        video + audio > 0
      else { throw Problem("A local capture pipe is required.") }
      if video > 0 { try await PhysicalAccess.authorize(true) }
      if audio > 0 { try await PhysicalAccess.authorize(false) }
      try await Task.detached(priority: .userInitiated) {
        let capture = Capture(mic: audio, camera: video)
        try capture.start()
        try capture.deliver()
      }.value
    } catch {
      FileHandle.standardError.write(Data((error.localizedDescription + "\n").utf8))
      exit(1)
    }
  }
}
