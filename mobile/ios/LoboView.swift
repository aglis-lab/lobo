// iOS UIKit host view driving `lobo::ffi` (`include/lobo.h`).
// Supports safe areas (notch / Dynamic Island / home indicator), soft keyboard (`UIKeyInput`),
// keyboard `view_insets`, multi-touch, dark mode, suspend/resume, and `UIPasteboard`.

import UIKit

public final class LoboView: UIView, UIKeyInput {
  private var handle: OpaquePointer?
  private var displayLink: CADisplayLink?
  private var needsTick = true
  private var currentKeyboardType: UIKeyboardType = .default
  private var isSecureInput = false

  public override init(frame: CGRect) {
    super.init(frame: frame)
    commonInit()
  }

  public required init?(coder: NSCoder) {
    super.init(coder: coder)
    commonInit()
  }

  deinit {
    NotificationCenter.default.removeObserver(self)
    displayLink?.invalidate()
    if let h = handle {
      lobo_engine_destroy(h)
    }
  }

  private func commonInit() {
    isMultipleTouchEnabled = true
    contentScaleFactor = UIScreen.main.scale
    let ud = Unmanaged.passUnretained(self).toOpaque()
    handle = lobo_engine_create(
      Float(max(bounds.width, 1)),
      Float(max(bounds.height, 1)),
      Float(contentScaleFactor),
      { userData in
        guard let userData = userData else { return }
        let view = Unmanaged<LoboView>.fromOpaque(userData).takeUnretainedValue()
        DispatchQueue.main.async { view.scheduleTick() }
      },
      ud
    )
    syncTheme()
    syncSafeArea()

    NotificationCenter.default.addObserver(
      self, selector: #selector(onKeyboardChange(_:)),
      name: UIResponder.keyboardWillChangeFrameNotification, object: nil
    )
    NotificationCenter.default.addObserver(
      self, selector: #selector(onDidEnterBackground),
      name: UIApplication.didEnterBackgroundNotification, object: nil
    )
    NotificationCenter.default.addObserver(
      self, selector: #selector(onWillEnterForeground),
      name: UIApplication.willEnterForegroundNotification, object: nil
    )

    let link = CADisplayLink(target: self, selector: #selector(onDisplayLink))
    link.add(to: .main, forMode: .common)
    link.isPaused = true
    displayLink = link
    scheduleTick()
  }

  private func scheduleTick() {
    needsTick = true
    displayLink?.isPaused = false
  }

  @objc private func onDisplayLink() {
    guard needsTick, let h = handle else {
      displayLink?.isPaused = true
      return
    }
    needsTick = false
    var info = LoboTickInfo()
    let hasFrame = lobo_engine_tick(h, &info)
    if hasFrame {
      var pw: UInt32 = 0
      var ph: UInt32 = 0
      if let ptr = lobo_engine_pixels(h, &pw, &ph), pw > 0, ph > 0 {
        let len = Int(pw) * Int(ph) * 4
        let data = Data(bytes: ptr, count: len)
        if let provider = CGDataProvider(data: data as CFData),
           let cgImage = CGImage(
             width: Int(pw),
             height: Int(ph),
             bitsPerComponent: 8,
             bitsPerPixel: 32,
             bytesPerRow: Int(pw) * 4,
             space: CGColorSpaceCreateDeviceRGB(),
             bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
             provider: provider,
             decode: nil,
             shouldInterpolate: false,
             intent: .defaultIntent
           ) {
          layer.contents = cgImage
          layer.contentsScale = contentScaleFactor
        }
      }
    }
    syncKeyboard(info: info)
    if info.request_next_frame {
      needsTick = true
    } else {
      displayLink?.isPaused = true
    }
  }

  private func syncKeyboard(info: LoboTickInfo) {
    if info.ime_enabled {
      currentKeyboardType = mapKeyboardType(info.ime_input_type)
      isSecureInput = (info.ime_input_type == UInt32(LOBO_INPUT_PASSWORD))
      if !isFirstResponder {
        becomeFirstResponder()
      }
    } else if isFirstResponder {
      resignFirstResponder()
    }
  }

  private func mapKeyboardType(_ code: UInt32) -> UIKeyboardType {
    switch code {
    case UInt32(LOBO_INPUT_NUMBER): return .decimalPad
    case UInt32(LOBO_INPUT_EMAIL): return .emailAddress
    case UInt32(LOBO_INPUT_PHONE): return .phonePad
    case UInt32(LOBO_INPUT_URL): return .URL
    default: return .default
    }
  }

  public override func layoutSubviews() {
    super.layoutSubviews()
    guard let h = handle else { return }
    lobo_engine_resize(h, Float(max(bounds.width, 1)), Float(max(bounds.height, 1)), Float(contentScaleFactor))
    syncSafeArea()
    scheduleTick()
  }

  public override func safeAreaInsetsDidChange() {
    super.safeAreaInsetsDidChange()
    syncSafeArea()
  }

  public override func traitCollectionDidChange(_ previousTraitCollection: UITraitCollection?) {
    super.traitCollectionDidChange(previousTraitCollection)
    syncTheme()
  }

  private func syncSafeArea() {
    guard let h = handle else { return }
    let i = safeAreaInsets
    lobo_engine_set_safe_area(h, Float(i.left), Float(i.top), Float(i.right), Float(i.bottom))
    scheduleTick()
  }

  private func syncTheme() {
    guard let h = handle else { return }
    lobo_engine_set_dark_mode(h, traitCollection.userInterfaceStyle == .dark)
    scheduleTick()
  }

  @objc private func onKeyboardChange(_ note: Notification) {
    guard let h = handle,
          let frameVal = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? NSValue else {
      return
    }
    let kbInView = convert(frameVal.cgRectValue, from: nil)
    let overlap = max(0, bounds.maxY - kbInView.minY)
    lobo_engine_set_view_insets(h, 0, 0, 0, Float(overlap))
    scheduleTick()
  }

  @objc private func onDidEnterBackground() {
    guard let h = handle else { return }
    displayLink?.isPaused = true
    lobo_engine_suspend(h)
  }

  @objc private func onWillEnterForeground() {
    guard let h = handle else { return }
    lobo_engine_resume(h)
    scheduleTick()
  }

  // MARK: - Multi-touch
  public override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
    dispatchTouches(touches, phase: UInt32(LOBO_TOUCH_DOWN))
  }
  public override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
    dispatchTouches(touches, phase: UInt32(LOBO_TOUCH_MOVE))
  }
  public override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
    dispatchTouches(touches, phase: UInt32(LOBO_TOUCH_UP))
  }
  public override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
    dispatchTouches(touches, phase: UInt32(LOBO_TOUCH_CANCEL))
  }

  private func dispatchTouches(_ touches: Set<UITouch>, phase: UInt32) {
    guard let h = handle else { return }
    for t in touches {
      let pt = t.location(in: self)
      let pid = UInt64(UInt(bitPattern: ObjectIdentifier(t)))
      if lobo_engine_touch(h, phase, pid, Float(pt.x), Float(pt.y)) {
        scheduleTick()
      }
    }
  }

  // MARK: - UIKeyInput (Soft Keyboard & IME)
  public override var canBecomeFirstResponder: Bool { true }
  public var hasText: Bool { true }
  public var keyboardType: UIKeyboardType {
    get { currentKeyboardType }
    set { currentKeyboardType = newValue }
  }
  public var isSecureTextEntry: Bool {
    get { isSecureInput }
    set { isSecureInput = newValue }
  }

  public func insertText(_ text: String) {
    guard let h = handle else { return }
    if let paste = UIPasteboard.general.string {
      paste.utf8CString.withUnsafeBufferPointer { buf in
        if let base = buf.baseAddress {
          lobo_engine_set_clipboard(UnsafeRawPointer(base).assumingMemoryBound(to: UInt8.self), max(0, buf.count - 1))
        }
      }
    }
    text.utf8CString.withUnsafeBufferPointer { buf in
      if let base = buf.baseAddress {
        let len = max(0, buf.count - 1)
        let _ = lobo_engine_ime_commit(h, UnsafeRawPointer(base).assumingMemoryBound(to: UInt8.self), len)
      }
    }
    scheduleTick()
  }

  public func deleteBackward() {
    guard let h = handle else { return }
    let _ = lobo_engine_key(h, 0x7F, 0)
    scheduleTick()
  }

  // MARK: - UIAccessibility (VoiceOver)
  private struct A11yTreePayload: Decodable {
    struct Node: Decodable {
      struct Data: Decodable {
        let role: String
        let label: String?
        let value: String?
        let hint: String?
        let disabled: Bool
      }
      let id: UInt64
      let x: CGFloat
      let y: CGFloat
      let width: CGFloat
      let height: CGFloat
      let data: Data
    }
    let nodes: [Node]
  }

  private final class LoboAccessibilityElement: UIAccessibilityElement {
    weak var owner: LoboView?
    let nodeId: UInt64
    init(container: LoboView, nodeId: UInt64) {
      self.owner = container
      self.nodeId = nodeId
      super.init(accessibilityContainer: container)
    }
    override func accessibilityActivate() -> Bool {
      guard let owner = owner, let h = owner.handle else { return false }
      let ok = lobo_engine_accessibility_action(h, nodeId, 0, nil, 0)
      if ok { owner.scheduleTick() }
      return ok
    }
  }

  public override var accessibilityElements: [Any]? {
    get {
      guard let h = handle else { return [] }
      let needed = lobo_engine_accessibility_json(h, nil, 0)
      guard needed > 0 else { return [] }
      var buf = [UInt8](repeating: 0, count: needed)
      let written = lobo_engine_accessibility_json(h, &buf, buf.count)
      guard written > 0,
            let payload = try? JSONDecoder().decode(A11yTreePayload.self, from: Data(buf.prefix(written))) else {
        return []
      }
      return payload.nodes.filter { $0.id != 0 }.map { node in
        let el = LoboAccessibilityElement(container: self, nodeId: node.id)
        el.accessibilityFrameInContainerSpace = CGRect(x: node.x, y: node.y, width: node.width, height: node.height)
        el.accessibilityLabel = node.data.label
        el.accessibilityValue = node.data.value
        el.accessibilityHint = node.data.hint
        if node.data.role == "Button" {
          el.accessibilityTraits = node.data.disabled ? [.button, .notEnabled] : [.button]
        }
        return el
      }
    }
    set {}
  }
}
