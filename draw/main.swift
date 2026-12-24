// kiri-draw (#261) — MacBook のトラックパッドを「絶対座標のペンタブレット」として使う手書きアプリ
//
// 描いた図を AI への指示に使うためのもの。kiri の :Draw(と kiri-hub draw)が 'drawprg' として起動し、
// スケッチのディレクトリ(作業ディレクトリの .kiri/sketch/)を最後の引数に渡す。⌘S で PNG をそこへ保存し、
// クリップボードにも入れる(Claude Code のプロンプトで Ctrl-V で貼れる)。MCP の kiri_sketch は、
// そこの最新の絵を AI に渡す。ほかの描くプログラムも、同じ約束(渡されたディレクトリに画像を保存する)を守れば
// 'drawprg' に置ける。
//
// 描画モード(Control か Space)中は、トラックパッド上の位置がそのまま表示中の範囲の位置になる。
// Control は左右どちらでもよく、トラックパッドに指を置いたまま押しやすい(Space は親指がトラックパッドとぶつかる)。
// 位置は公開 API の NSTouch.normalizedPosition から取り、描画モード中はカーソルを固定する。
// 描画モードでないときはふつうのマウス操作で、ドラッグした範囲を拡大できる。
// Return で、ポインタの位置(描画モード中は指の位置)に文字を打って入れられる(日本語の入力もできる)。
// 手で書くより速く、AI も読み違えない。文字もストロークの 1 つとして持つので、取り消しも消しゴムも同じに効く。
//
// ビルド: draw/build.sh   実行: kiri-draw [DIR](DIR を省くと今のディレクトリの .kiri/sketch/)
import Cocoa

// MARK: - 保存先

let usage = "usage: kiri-draw [DIR]\nDraw with the trackpad; Cmd-S saves a PNG in DIR (default: ./.kiri/sketch) and copies it to the clipboard."

/// 絵の保存先: 引数のディレクトリ(:Draw が渡す .kiri/sketch/)、なければ今のディレクトリの .kiri/sketch/
let saveDir: URL = {
    let args = Array(CommandLine.arguments.dropFirst())
    if args.count > 1 || args.first?.hasPrefix("-") == true {
        FileHandle.standardError.write((usage + "\n").data(using: .utf8)!)
        exit(args.first == "-h" || args.first == "--help" ? 0 : 2)
    }
    if let d = args.first {
        return URL(fileURLWithPath: (d as NSString).expandingTildeInPath, isDirectory: true).standardizedFileURL
    }
    return URL(fileURLWithPath: FileManager.default.currentDirectoryPath, isDirectory: true)
        .appendingPathComponent(".kiri", isDirectory: true).appendingPathComponent("sketch", isDirectory: true)
}()

/// 保存する PNG の幅(画素)。キャンバスの幅と同じなので、キャンバスの座標 1 が 1 画素で、線の太さも描いたときのまま。
/// AI は長い辺が 2500 画素ほどを超える画像を縮めて読むので、それより小さくしてある(前は 2 倍の 4800 だった)
let saveWidth: CGFloat = 2400

/// 人に見せる保存先(ホームは ~ にする)
func shown(_ url: URL) -> String { (url.path as NSString).abbreviatingWithTildeInPath }

// MARK: - インク

struct Ink {
    let name: String
    let color: CGColor
}

let inks: [Ink] = [
    Ink(name: "黒", color: CGColor(srgbRed: 0.10, green: 0.10, blue: 0.12, alpha: 1)),
    Ink(name: "赤", color: CGColor(srgbRed: 0.86, green: 0.16, blue: 0.16, alpha: 1)),
    Ink(name: "青", color: CGColor(srgbRed: 0.12, green: 0.36, blue: 0.86, alpha: 1)),
    Ink(name: "緑", color: CGColor(srgbRed: 0.10, green: 0.55, blue: 0.26, alpha: 1)),
    Ink(name: "橙", color: CGColor(srgbRed: 0.95, green: 0.55, blue: 0.10, alpha: 1)),
    Ink(name: "紫", color: CGColor(srgbRed: 0.50, green: 0.26, blue: 0.70, alpha: 1)),
]

// MARK: - ストローク

struct Stroke {
    var points: [CGPoint] = []   // キャンバス座標(左下原点)
    var widths: [CGFloat] = []   // 各点の線幅(キャンバス座標)
    var color: CGColor
    var eraser: Bool
    var text: String? = nil      // 打って入れた文字: points[0] が左端の baseline
    var fontSize: CGFloat = 0    // その大きさ(キャンバス座標)

    /// clearEraser = true: 消しゴムは透明で塗る(ビットマップ用) / false: 白で塗る(描画中プレビュー用)
    func render(in ctx: CGContext, clearEraser: Bool) {
        guard let first = points.first else { return }
        ctx.saveGState()
        defer { ctx.restoreGState() }
        if let text {
            let s = NSAttributedString(string: text, attributes: [
                .font: textFont(fontSize),
                NSAttributedString.Key(kCTForegroundColorAttributeName as String): color,
            ])
            ctx.textMatrix = .identity
            ctx.textPosition = first
            CTLineDraw(CTLineCreateWithAttributedString(s), ctx)
            return
        }
        let white = CGColor(gray: 1, alpha: 1)
        if eraser && clearEraser { ctx.setBlendMode(.clear) }
        ctx.setStrokeColor(eraser ? white : color)
        ctx.setFillColor(eraser ? white : color)
        ctx.setLineCap(.round)
        ctx.setLineJoin(.round)

        let n = points.count
        if n == 1 {
            let r = widths[0] / 2
            ctx.fillEllipse(in: CGRect(x: first.x - r, y: first.y - r, width: 2 * r, height: 2 * r))
            return
        }
        // 隣り合う点の中点を通る二次ベジェで滑らかにつなぐ。線幅が点ごとに違うので区間ごとに描く
        var start = first
        var wStart = widths[0]
        for i in 1..<(n - 1) {
            let end = mid(points[i], points[i + 1])
            let wEnd = (widths[i] + widths[i + 1]) / 2
            ctx.setLineWidth((wStart + wEnd) / 2)
            ctx.move(to: start)
            ctx.addQuadCurve(to: end, control: points[i])
            ctx.strokePath()
            start = end
            wStart = wEnd
        }
        ctx.setLineWidth((wStart + widths[n - 1]) / 2)
        ctx.move(to: start)
        ctx.addLine(to: points[n - 1])
        ctx.strokePath()
    }
}

/// 打って入れる文字のフォント(日本語はシステムのフォールバックでヒラギノになる)
func textFont(_ size: CGFloat) -> NSFont { NSFont.systemFont(ofSize: max(size, 1)) }

func mid(_ a: CGPoint, _ b: CGPoint) -> CGPoint { CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2) }

func makeBitmapContext(_ w: Int, _ h: Int) -> CGContext {
    let ctx = CGContext(data: nil, width: max(w, 1), height: max(h, 1),
                        bitsPerComponent: 8, bytesPerRow: 0,
                        space: CGColorSpace(name: CGColorSpace.sRGB)!,
                        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.setShouldAntialias(true)
    return ctx
}

// MARK: - 表示用キャッシュ

/// 確定したストロークを、キャンバスの一部(region)を画面の画素数に拡大したビットマップへ描いておく。
/// 拡大しても線がぼやけないよう、範囲や大きさが変わるたびにベクタから描き直す。
final class StrokeCache {
    private var ctx: CGContext?
    private(set) var image: CGImage?
    private var region = CGRect.null
    private var pixels = CGSize.zero
    var dirty = true

    func update(region: CGRect, pixels: CGSize, strokes: [Stroke]) {
        guard dirty || ctx == nil || region != self.region || pixels != self.pixels else { return }
        self.region = region
        self.pixels = pixels
        dirty = false
        let w = Int(pixels.width.rounded()), h = Int(pixels.height.rounded())
        let c = makeBitmapContext(w, h)
        c.scaleBy(x: CGFloat(max(w, 1)) / region.width, y: CGFloat(max(h, 1)) / region.height)
        c.translateBy(x: -region.minX, y: -region.minY)
        for s in strokes { s.render(in: c, clearEraser: true) }
        ctx = c
        image = strokes.isEmpty ? nil : c.makeImage()
    }

    func add(_ s: Stroke) {
        guard let ctx, !dirty else { return }
        s.render(in: ctx, clearEraser: true)
        image = ctx.makeImage()
    }
}

// MARK: - 描画ビュー

final class DrawView: NSView {
    private var canvasSize = CGSize(width: 2400, height: 1500)
    private var viewRect = CGRect(x: 0, y: 0, width: 2400, height: 1500)   // 表示中(=トラックパッドが対応する)範囲
    private var strokes: [Stroke] = []
    private var undoStack: [[Stroke]] = []
    private var redoStack: [[Stroke]] = []
    private var current: Stroke?
    private let mainCache = StrokeCache()
    private let miniCache = StrokeCache()

    // 入力の状態
    private var activeTouch: (any NSCopying & NSObjectProtocol)?
    private var cursor: CGPoint?            // 指の位置(キャンバス座標・平滑化後)
    private var lastNorm: CGPoint?
    private var lastSampleTime: TimeInterval = 0
    private var speedFactor: CGFloat = 1    // 速く動かすほど細くする係数
    private var mouseIsDown = false
    private var pressure: CGFloat = 0
    private var dragStart: CGPoint?         // 範囲選択(ビュー座標)
    private var dragNow: CGPoint?

    // モードと設定
    private(set) var drawing = false        // 描画モード
    private var holdToDraw = true           // true: Control / Space を押している間だけ描画モード / false: 押すたびに切替
    private var controlDown = false         // Control が押されているか(flagsChanged で、押した・離したを知る)
    private var pressMode = false           // false: 触れたら描く / true: 押し込んでいる間だけ描く(筆圧あり)
    private var inkIndex = 0
    private var eraser = false
    private var baseWidth: CGFloat = 6      // 画面上の見た目の太さ(全体表示のときのキャンバス座標)
    private var showHelp = true

    private var toast: String?
    private var toastSeq = 0

    // 打って入れる文字
    private var textField: NSTextField?     // 打っている欄(開いている間だけある)
    private var textAt = CGPoint.zero       // その文字の位置(キャンバス座標、左端の baseline)
    private var textSize: CGFloat = 0       // その文字の大きさ(キャンバス座標)
    private var nextLine: (at: CGPoint, mouse: CGPoint)?   // 確定した文字の次の行と、確定したときのポインタの位置

    override init(frame: NSRect) {
        super.init(frame: frame)
        allowedTouchTypes = [.indirect]
        wantsRestingTouches = false
        pressureConfiguration = NSPressureConfiguration(pressureBehavior: .primaryGeneric)
    }

    required init?(coder: NSCoder) { fatalError("not used") }

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    // MARK: 座標

    private var aspect: CGFloat { canvasSize.width / canvasSize.height }
    private var fullRect: CGRect { CGRect(origin: .zero, size: canvasSize) }
    private var zoom: CGFloat { canvasSize.width / viewRect.width }
    private var isZoomed: Bool { zoom > 1.001 }
    private var hudHeight: CGFloat { showHelp ? 82 : 38 }

    /// キャンバスを映す画面上の枠
    private var displayRect: CGRect {
        let margin: CGFloat = 20
        let availW = bounds.width - margin * 2
        let availH = bounds.height - hudHeight - margin
        let k = max(min(availW / canvasSize.width, availH / canvasSize.height), 0.01)
        let w = canvasSize.width * k, h = canvasSize.height * k
        return CGRect(x: (bounds.width - w) / 2, y: margin + (availH - h) / 2, width: w, height: h)
    }

    /// キャンバス座標 1 あたりの画面上の大きさ
    private var viewScale: CGFloat { displayRect.width / viewRect.width }

    private func toDisplay(_ p: CGPoint) -> CGPoint {
        let d = displayRect, k = viewScale
        return CGPoint(x: d.minX + (p.x - viewRect.minX) * k, y: d.minY + (p.y - viewRect.minY) * k)
    }

    private func toCanvas(_ p: CGPoint) -> CGPoint {
        let d = displayRect, k = viewScale
        return CGPoint(x: viewRect.minX + (p.x - d.minX) / k, y: viewRect.minY + (p.y - d.minY) / k)
    }

    private func toDisplay(_ r: CGRect) -> CGRect {
        let a = toDisplay(CGPoint(x: r.minX, y: r.minY)), b = toDisplay(CGPoint(x: r.maxX, y: r.maxY))
        return CGRect(x: a.x, y: a.y, width: b.x - a.x, height: b.y - a.y)
    }

    private func canvasPoint(_ t: NSTouch) -> CGPoint {
        CGPoint(x: viewRect.minX + t.normalizedPosition.x * viewRect.width,
                y: viewRect.minY + t.normalizedPosition.y * viewRect.height)
    }

    private func isActive(_ t: NSTouch) -> Bool {
        guard let id = activeTouch else { return false }
        return t.identity.isEqual(id)
    }

    /// キャンバスの縦横比をトラックパッドの実寸に合わせる(まだ何も描いていないときだけ)
    private func fitCanvas(toDevice d: CGSize) {
        guard d.width > 0, d.height > 0, strokes.isEmpty, current == nil, undoStack.isEmpty else { return }
        let w: CGFloat = 2400
        let h = (w * d.height / d.width).rounded()
        guard abs(h - canvasSize.height) >= 1 else { return }
        canvasSize = CGSize(width: w, height: h)
        viewRect = fullRect
        invalidateCaches()
    }

    // MARK: 拡大・移動

    /// 中心と幅から、キャンバスの縦横比に合わせてキャンバス内に収めた範囲を作る(最大 16 倍)
    private func region(center c: CGPoint, width w0: CGFloat) -> CGRect {
        let w = min(max(w0, canvasSize.width / 16), canvasSize.width)
        let h = w / aspect
        let x = min(max(c.x - w / 2, 0), canvasSize.width - w)
        let y = min(max(c.y - h / 2, 0), canvasSize.height - h)
        return CGRect(x: x, y: y, width: w, height: h)
    }

    /// 画面上で選んだ矩形を含む、縦横比を合わせた範囲
    private func fittedRegion(_ sel: CGRect) -> CGRect {
        let a = toCanvas(CGPoint(x: sel.minX, y: sel.minY)), b = toCanvas(CGPoint(x: sel.maxX, y: sel.maxY))
        let w = max(b.x - a.x, (b.y - a.y) * aspect)
        return region(center: CGPoint(x: (a.x + b.x) / 2, y: (a.y + b.y) / 2), width: w)
    }

    private func zoomTo(_ r: CGRect) {
        endStroke()
        viewRect = r
        cursor = nil   // 次に指が動いたとき新しい範囲で位置を取り直す
        needsDisplay = true
    }

    private func resetZoom() { zoomTo(fullRect) }

    private func pan(_ fx: CGFloat, _ fy: CGFloat) {
        zoomTo(region(center: CGPoint(x: viewRect.midX + fx * viewRect.width, y: viewRect.midY + fy * viewRect.height),
                      width: viewRect.width))
    }

    override func setFrameSize(_ newSize: NSSize) {
        endText(keep: true)   // 欄の位置が合わなくなるので、窓の大きさが変わったら確定する
        super.setFrameSize(newSize)
    }

    override func scrollWheel(with event: NSEvent) {
        guard !drawing, isZoomed, textField == nil else { return }
        var dx = event.scrollingDeltaX, dy = event.scrollingDeltaY
        if !event.hasPreciseScrollingDeltas { dx *= 10; dy *= 10 }
        let k = 1 / viewScale
        viewRect = region(center: CGPoint(x: viewRect.midX - dx * k, y: viewRect.midY + dy * k), width: viewRect.width)
        needsDisplay = true
    }

    override func magnify(with event: NSEvent) {
        guard !drawing, textField == nil else { return }
        let p = convert(event.locationInWindow, from: nil)
        let anchor = displayRect.contains(p) ? toCanvas(p) : CGPoint(x: viewRect.midX, y: viewRect.midY)
        let fx = (anchor.x - viewRect.minX) / viewRect.width
        let fy = (anchor.y - viewRect.minY) / viewRect.height
        let w = min(max(viewRect.width / (1 + event.magnification), canvasSize.width / 16), canvasSize.width)
        let h = w / aspect
        viewRect = region(center: CGPoint(x: anchor.x - fx * w + w / 2, y: anchor.y - fy * h + h / 2), width: w)
        needsDisplay = true
    }

    // MARK: タッチ

    private var penShouldBeDown: Bool { drawing && (pressMode ? mouseIsDown : true) }

    override func touchesBegan(with event: NSEvent) {
        let touching = event.touches(matching: .touching, in: self)
        if activeTouch != nil, !touching.contains(where: isActive) {   // 終わりを取りこぼした指を捨てる
            endStroke()
            activeTouch = nil
        }
        if activeTouch == nil, let t = event.touches(matching: .began, in: self).first {
            fitCanvas(toDevice: t.deviceSize)
            activeTouch = t.identity
            cursor = canvasPoint(t)
            lastNorm = t.normalizedPosition
            lastSampleTime = event.timestamp
            speedFactor = 1
            if penShouldBeDown { beginStroke() }
        } else if drawing, let s = current, s.points.count < 6, touching.count >= 2 {
            current = nil   // 描き始めてすぐ 2 本目の指 → スクロール等のジェスチャとみなして捨てる
        }
        needsDisplay = true
    }

    override func touchesMoved(with event: NSEvent) {
        guard let t = event.touches(matching: .moved, in: self).first(where: isActive) else { return }
        let raw = canvasPoint(t)
        let prev = cursor ?? raw
        let p = CGPoint(x: prev.x + (raw.x - prev.x) * 0.6, y: prev.y + (raw.y - prev.y) * 0.6)
        // 速さはトラックパッド上の動きで測る(拡大していても同じ手の動きなら同じ太さ)
        let n = t.normalizedPosition
        let ln = lastNorm ?? n
        let dt = max(event.timestamp - lastSampleTime, 1.0 / 240)
        let speed = hypot(n.x - ln.x, n.y - ln.y) * 2400 / dt
        lastNorm = n
        lastSampleTime = event.timestamp
        let target = min(max(1.25 - speed / 5000, 0.55), 1.25)
        speedFactor += (target - speedFactor) * 0.25
        cursor = p
        if current == nil {
            if penShouldBeDown { beginStroke() }
        } else {
            addPoint(p)
        }
        needsDisplay = true
    }

    override func touchesEnded(with event: NSEvent) { touchLifted(event.touches(matching: .ended, in: self)) }
    override func touchesCancelled(with event: NSEvent) { touchLifted(event.touches(matching: .cancelled, in: self)) }

    private func touchLifted(_ touches: Set<NSTouch>) {
        guard touches.contains(where: isActive) else { return }
        endStroke()
        activeTouch = nil
        cursor = nil
        needsDisplay = true
    }

    // MARK: マウス(描画モード: 押し込み / それ以外: 範囲選択で拡大)

    override func mouseDown(with event: NSEvent) {
        if textField != nil {   // 欄の外をクリック: 打った文字を確定する
            endText(keep: true)
            return
        }
        window?.makeFirstResponder(self)
        if drawing {
            mouseIsDown = true
            if pressMode, current == nil { beginStroke() }
        } else {
            let p = convert(event.locationInWindow, from: nil)
            if event.clickCount == 2 {
                resetZoom()
            } else if displayRect.contains(p) {
                dragStart = p
                dragNow = p
            }
        }
        needsDisplay = true
    }

    override func mouseDragged(with event: NSEvent) {
        guard !drawing, dragStart != nil else { return }
        dragNow = convert(event.locationInWindow, from: nil)
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        if drawing {
            mouseIsDown = false
            pressure = 0
            if pressMode { endStroke() }
        } else if let sel = selection {
            if sel.width > 12 || sel.height > 12 { zoomTo(fittedRegion(sel)) }
        }
        dragStart = nil
        dragNow = nil
        needsDisplay = true
    }

    private var selection: CGRect? {
        guard let a = dragStart, let b = dragNow else { return nil }
        let r = CGRect(x: min(a.x, b.x), y: min(a.y, b.y), width: abs(a.x - b.x), height: abs(a.y - b.y))
        return r.intersection(displayRect)
    }

    override func pressureChange(with event: NSEvent) {
        pressure = CGFloat(event.pressure)
        if drawing && pressMode { needsDisplay = true }
    }

    // MARK: 描画モード

    /// カーソルを固定して隠す。指を動かしてもカーソルが動かず、クリックもこのビューに届く
    func enterDraw() {
        guard !drawing, textField == nil, let window, NSApp.isActive else { return }
        drawing = true
        dragStart = nil
        dragNow = nil
        let mouse = convert(window.mouseLocationOutsideOfEventStream, from: nil)
        if !displayRect.contains(mouse) {   // タッチはカーソルの下のビューに届くので、外にあれば枠の中へ移す
            let r = window.convertToScreen(convert(displayRect, to: nil))
            let primaryHeight = NSScreen.screens.first?.frame.height ?? 0
            CGWarpMouseCursorPosition(CGPoint(x: r.midX, y: primaryHeight - r.midY))
        }
        CGAssociateMouseAndMouseCursorPosition(0)
        NSCursor.hide()
        if penShouldBeDown, activeTouch != nil { beginStroke() }
        needsDisplay = true
    }

    func exitDraw() {
        guard drawing else { return }
        endStroke()
        drawing = false
        mouseIsDown = false
        pressure = 0
        CGAssociateMouseAndMouseCursorPosition(1)
        NSCursor.unhide()
        needsDisplay = true
    }

    // MARK: ストローク操作

    /// いまの線幅(キャンバス座標)。画面上の見た目が拡大率によらず同じになるよう拡大率で割る
    private var currentWidth: CGFloat {
        let w: CGFloat
        if eraser {
            w = baseWidth * 4
        } else if pressMode {
            w = baseWidth * (0.35 + 1.3 * min(max(pressure, 0), 1))
        } else {
            w = baseWidth * speedFactor
        }
        return w / zoom
    }

    private func beginStroke() {
        guard let c = cursor else { return }
        current = Stroke(points: [c], widths: [currentWidth], color: inks[inkIndex].color, eraser: eraser)
    }

    private func addPoint(_ p: CGPoint) {
        guard let last = current?.points.last else { return }
        if hypot(p.x - last.x, p.y - last.y) < 0.75 / zoom { return }
        current?.points.append(p)
        current?.widths.append(currentWidth)
    }

    private func endStroke() {
        guard let s = current else { return }
        current = nil
        pushUndo()
        strokes.append(s)
        mainCache.add(s)
        miniCache.add(s)
        needsDisplay = true
    }

    private func invalidateCaches() {
        mainCache.dirty = true
        miniCache.dirty = true
    }

    private func pushUndo() {
        undoStack.append(strokes)
        if undoStack.count > 300 { undoStack.removeFirst() }
        redoStack.removeAll()
    }

    private func undo() {
        guard let prev = undoStack.popLast() else { return }
        redoStack.append(strokes)
        strokes = prev
        invalidateCaches()
    }

    private func redo() {
        guard let next = redoStack.popLast() else { return }
        undoStack.append(strokes)
        strokes = next
        invalidateCaches()
    }

    private func clearAll() {
        endStroke()
        guard !strokes.isEmpty else { return }
        pushUndo()
        strokes = []
        invalidateCaches()
    }

    // MARK: 保存

    /// キャンバス全体を、幅 saveWidth 画素の白背景の PNG にする(高さはキャンバスの縦横比のまま)
    private func pngData() -> Data? {
        let s = saveWidth / canvasSize.width
        let w = Int(canvasSize.width * s), h = Int(canvasSize.height * s)
        let layer = makeBitmapContext(w, h)
        layer.scaleBy(x: s, y: s)
        for st in strokes { st.render(in: layer, clearEraser: true) }
        let out = makeBitmapContext(w, h)
        let rect = CGRect(x: 0, y: 0, width: w, height: h)
        out.setFillColor(CGColor(gray: 1, alpha: 1))
        out.fill(rect)
        if let img = layer.makeImage() { out.draw(img, in: rect) }
        guard let cg = out.makeImage() else { return nil }
        return NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])
    }

    /// 保存先へ PNG を書き、クリップボードにも入れる(Claude Code のプロンプトで Ctrl-V で貼れる)
    private func save() {
        endStroke()
        guard let data = pngData() else { flash("保存に失敗しました"); return }
        let f = DateFormatter()
        f.dateFormat = "yyyyMMdd-HHmmss"
        let url = saveDir.appendingPathComponent("draw-\(f.string(from: Date())).png")
        do {
            try FileManager.default.createDirectory(at: saveDir, withIntermediateDirectories: true)
            try data.write(to: url)
            let pb = NSPasteboard.general
            pb.clearContents()
            pb.setData(data, forType: .png)
            flash("保存してクリップボードに入れました: \(shown(url))   (Claude Code で Ctrl-V / kiri_sketch)")
        } catch {
            flash("保存に失敗: \(error.localizedDescription)")
        }
    }

    private func flash(_ msg: String) {
        toast = msg
        toastSeq += 1
        let seq = toastSeq
        needsDisplay = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [weak self] in
            guard let self, self.toastSeq == seq else { return }
            self.toast = nil
            self.needsDisplay = true
        }
    }

    // MARK: キー

    override func keyDown(with event: NSEvent) {
        switch event.keyCode {
        case 49:  // Space: 描画モード
            if !event.isARepeat {
                if holdToDraw || !drawing { enterDraw() } else { exitDraw() }
            }
            return
        case 53:  // Esc: 描画モードを抜ける
            exitDraw()
            return
        case 36, 76:  // Return / Enter: 文字を打って入れる
            beginText()
            return
        case 51, 117:  // Delete
            clearAll()
        case 123: pan(-0.5, 0)
        case 124: pan(0.5, 0)
        case 125: pan(0, -0.5)
        case 126: pan(0, 0.5)
        default:
            guard let ch = event.charactersIgnoringModifiers?.lowercased() else { return }
            switch ch {
            case "1", "2", "3", "4", "5", "6":
                inkIndex = Int(ch)! - 1
                eraser = false
            case "e":
                endStroke()
                eraser.toggle()
            case "[", "-":
                baseWidth = max(1, baseWidth - (baseWidth > 10 ? 2 : 1))
            case "]", "=", "+":
                baseWidth = min(60, baseWidth + (baseWidth >= 10 ? 2 : 1))
            case "t":
                exitDraw()
                holdToDraw.toggle()
                flash(holdToDraw ? "Control / Space を押している間だけ描画モード" : "Control / Space を押すたびに描画モードを ON / OFF")
            case "m":
                endStroke()
                pressMode.toggle()
                flash(pressMode ? "押し込みペン: 指で位置を合わせ、トラックパッドを押し込んでいる間だけ描く(押す強さで太さが変わる)"
                                : "タッチペン: 描画モード中は触れたら描く")
            case "0", "f":
                resetZoom()
            case "c":
                clearAll()
            case "h":
                showHelp.toggle()
            default:
                super.keyDown(with: event)
                return
            }
        }
        needsDisplay = true
    }

    override func keyUp(with event: NSEvent) {
        if event.keyCode == 49, holdToDraw { exitDraw() }
    }

    /// Control: Space と同じく描画モード。修飾キーは keyDown に来ないので、押した・離したをここで知る
    override func flagsChanged(with event: NSEvent) {
        let down = event.modifierFlags.contains(.control)
        guard down != controlDown else { return super.flagsChanged(with: event) }
        controlDown = down
        guard textField == nil else { return }   // 文字を打っている間は描画モードに入らない
        if down {
            if holdToDraw || !drawing { enterDraw() } else { exitDraw() }
        } else if holdToDraw {
            exitDraw()
        }
        needsDisplay = true
    }

    // Control を押したままのクリック(押し込みペン)が副ボタンのクリックとして届いても、ふつうのクリックと同じにする
    override func rightMouseDown(with event: NSEvent) {
        drawing ? mouseDown(with: event) : super.rightMouseDown(with: event)
    }

    override func rightMouseUp(with event: NSEvent) {
        drawing ? mouseUp(with: event) : super.rightMouseUp(with: event)
    }

    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard event.modifierFlags.contains(.command),
              let ch = event.charactersIgnoringModifiers?.lowercased() else {
            return super.performKeyEquivalent(with: event)
        }
        if textField != nil {   // 打っている間: ⌘S は確定して保存、ほかは欄に任せる(⌘V で貼るなど)
            guard ch == "s" else { return super.performKeyEquivalent(with: event) }
            endText(keep: true)
        }
        switch ch {
        case "z":
            endStroke()
            event.modifierFlags.contains(.shift) ? redo() : undo()
        case "s":
            save()
        case "o":
            exitDraw()
            try? FileManager.default.createDirectory(at: saveDir, withIntermediateDirectories: true)
            NSWorkspace.shared.open(saveDir)
        default:
            return super.performKeyEquivalent(with: event)
        }
        needsDisplay = true
        return true
    }

    // MARK: 文字

    /// 打って入れる文字の大きさ(キャンバス座標)。太さ([ ])に合わせ、画面上の見た目が拡大率によらず同じになるよう拡大率で割る
    private var textFontSize: CGFloat { baseWidth * 8 / zoom }

    private var textColor: CGColor { eraser ? inks[0].color : inks[inkIndex].color }

    /// Return: 文字を打つ欄を開く。位置は、描画モードなら指の位置、でなければポインタの位置(枠の外なら表示中の範囲の中央)。
    /// 確定した後、ポインタを動かさずにもう一度 Return を押すと、次の行に続ける
    private func beginText() {
        guard textField == nil, let window else { return }
        let mouse = convert(window.mouseLocationOutsideOfEventStream, from: nil)
        let at: CGPoint
        if drawing, let c = cursor {
            at = c
        } else if let n = nextLine, hypot(n.mouse.x - mouse.x, n.mouse.y - mouse.y) < 3 {
            at = n.at
        } else if displayRect.contains(mouse) {
            at = toCanvas(mouse)
        } else {
            at = CGPoint(x: viewRect.midX, y: viewRect.midY)
        }
        exitDraw()
        endStroke()
        textAt = at
        textSize = textFontSize
        let font = textFont(textSize * viewScale)
        let f = NSTextField(string: "")
        f.font = font
        f.textColor = NSColor(cgColor: textColor) ?? .black
        f.isBordered = false
        f.focusRingType = .none
        f.drawsBackground = true
        f.backgroundColor = NSColor(srgbRed: 1, green: 0.97, blue: 0.82, alpha: 1)
        f.cell?.usesSingleLineMode = true
        f.cell?.isScrollable = true
        f.delegate = self
        // 欄の文字が、確定したときに描かれる位置に重なるように置く(欄の文字は左に 2、下に 2 ほどの余白がある)
        let p = toDisplay(at)
        f.frame = CGRect(x: p.x - 2, y: p.y + font.descender - 2,
                         width: max(displayRect.maxX - p.x, 160), height: ceil(font.ascender - font.descender + 4))
        addSubview(f)
        window.makeFirstResponder(f)
        textField = f
        needsDisplay = true
    }

    /// 欄を閉じる。keep なら打った文字を絵に入れる(空なら入れない)
    fileprivate func endText(keep: Bool) {
        guard let f = textField else { return }
        textField = nil   // 先に外す: 欄を外すと編集の終わりが知らされ、またここへ来る
        let s = f.stringValue
        f.delegate = nil
        f.removeFromSuperview()
        window?.makeFirstResponder(self)
        if keep, !s.trimmingCharacters(in: .whitespaces).isEmpty {
            let t = Stroke(points: [textAt], widths: [0], color: textColor, eraser: false, text: s, fontSize: textSize)
            pushUndo()
            strokes.append(t)
            mainCache.add(t)
            miniCache.add(t)
            if let window {
                nextLine = (CGPoint(x: textAt.x, y: textAt.y - textSize * 1.35), convert(window.mouseLocationOutsideOfEventStream, from: nil))
            }
        }
        needsDisplay = true
    }

    // MARK: 描画

    private func miniRect(in d: CGRect) -> CGRect {
        let w = min(220, d.width * 0.25), h = w / aspect
        return CGRect(x: d.maxX - w - 12, y: d.maxY - h - 12, width: w, height: h)
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let g = NSGraphicsContext.current?.cgContext else { return }
        g.setFillColor(CGColor(gray: 0.16, alpha: 1))
        g.fill(bounds)

        let d = displayRect
        let k = viewScale
        let px = window?.backingScaleFactor ?? 2
        g.setFillColor(CGColor(gray: 1, alpha: 1))
        g.fill(d)
        mainCache.update(region: viewRect, pixels: CGSize(width: d.width * px, height: d.height * px), strokes: strokes)
        if let img = mainCache.image { g.draw(img, in: d) }

        // 描きかけの線
        if let s = current {
            g.saveGState()
            g.clip(to: d)
            g.translateBy(x: d.minX, y: d.minY)
            g.scaleBy(x: k, y: k)
            g.translateBy(x: -viewRect.minX, y: -viewRect.minY)
            s.render(in: g, clearEraser: false)
            g.restoreGState()
        }

        // 指の位置。描画モード外でも、Control / Space を押せばどこに描かれるかを薄く示す
        if let c = cursor, activeTouch != nil {
            let p = toDisplay(c)
            let rad = max(currentWidth * k / 2, 2) + 3
            let ring = CGRect(x: p.x - rad, y: p.y - rad, width: rad * 2, height: rad * 2)
            let penDown = current != nil
            g.setStrokeColor(penDown ? CGColor(srgbRed: 0.9, green: 0.3, blue: 0.2, alpha: 0.8)
                                     : CGColor(srgbRed: 0.15, green: 0.5, blue: 1, alpha: drawing ? 0.9 : 0.35))
            g.setLineWidth(1.5)
            g.strokeEllipse(in: ring)
            if !penDown {
                g.move(to: CGPoint(x: p.x - rad - 5, y: p.y)); g.addLine(to: CGPoint(x: p.x + rad + 5, y: p.y))
                g.move(to: CGPoint(x: p.x, y: p.y - rad - 5)); g.addLine(to: CGPoint(x: p.x, y: p.y + rad + 5))
                g.strokePath()
            }
        }

        // 範囲選択: 点線が選んだ矩形、実線が実際に拡大される範囲(縦横比を合わせたもの)
        if let sel = selection, sel.width > 2 || sel.height > 2 {
            let fit = toDisplay(fittedRegion(sel))
            g.setFillColor(CGColor(srgbRed: 0.15, green: 0.5, blue: 1, alpha: 0.08))
            g.fill(fit)
            g.setStrokeColor(CGColor(srgbRed: 0.15, green: 0.5, blue: 1, alpha: 0.9))
            g.setLineWidth(1.5)
            g.stroke(fit)
            g.setLineDash(phase: 0, lengths: [5, 4])
            g.setLineWidth(1)
            g.stroke(sel)
            g.setLineDash(phase: 0, lengths: [])
        }

        // 拡大中は全体図と表示範囲を右上に
        if isZoomed {
            let m = miniRect(in: d)
            miniCache.update(region: fullRect, pixels: CGSize(width: m.width * px, height: m.height * px), strokes: strokes)
            g.setFillColor(CGColor(gray: 1, alpha: 0.95))
            g.fill(m)
            if let img = miniCache.image { g.draw(img, in: m) }
            g.setStrokeColor(CGColor(gray: 0.5, alpha: 1))
            g.setLineWidth(1)
            g.stroke(m)
            let s = m.width / canvasSize.width
            let v = CGRect(x: m.minX + viewRect.minX * s, y: m.minY + viewRect.minY * s,
                           width: viewRect.width * s, height: viewRect.height * s)
            g.setStrokeColor(CGColor(srgbRed: 0.9, green: 0.3, blue: 0.2, alpha: 1))
            g.setLineWidth(1.5)
            g.stroke(v)
        }

        // 描画モード中は枠を色付きに
        if drawing {
            g.setStrokeColor(CGColor(srgbRed: 0.98, green: 0.6, blue: 0.15, alpha: 1))
            g.setLineWidth(3)
            g.stroke(d.insetBy(dx: -2, dy: -2))
        }

        drawHUD()
    }

    private func drawHUD() {
        let top = bounds.height
        var status = drawing ? "● 描画モード" : textField != nil ? "✎ 文字: Return で確定、Esc で取消" : "○ 通常"
        status += "     Control / Space: \(holdToDraw ? "押している間" : "押すたびに切替")"
        status += "     ペン: \(pressMode ? "押し込んで描く" : "触れたら描く")"
        status += "     色: \(eraser ? "消しゴム" : inks[inkIndex].name)     太さ: \(Int(baseWidth))"
        if isZoomed { status += String(format: "     拡大: %.1f倍", zoom) }
        if pressMode && drawing { status += String(format: "     筆圧: %.2f", pressure) }
        drawText(status, at: CGPoint(x: 52, y: top - 30), size: 14,
                 color: drawing ? NSColor(srgbRed: 1, green: 0.75, blue: 0.4, alpha: 1) : .white)

        // 現在色の見本
        let sw = CGRect(x: 22, y: top - 29, width: 18, height: 18)
        let g = NSGraphicsContext.current!.cgContext
        g.setFillColor(eraser ? CGColor(gray: 1, alpha: 1) : inks[inkIndex].color)
        g.fillEllipse(in: sw)
        g.setStrokeColor(CGColor(gray: 0.6, alpha: 1))
        g.setLineWidth(1)
        g.strokeEllipse(in: sw)

        if showHelp {
            let gray = NSColor(white: 0.68, alpha: 1)
            drawText("描く:  Control / Space 描画モード   T その動作(押している間/押すたび)   M ペン(触れたら/押し込み)   1-6 色   E 消しゴム   [ ] 太さ(文字の大きさも)   Return 文字を打つ   Esc 描画モードを抜ける",
                     at: CGPoint(x: 22, y: top - 54), size: 12, color: gray)
            drawText("見る:  ドラッグ 範囲を拡大   ダブルクリック / 0 全体表示   2本指 / 矢印 移動   ピンチ 拡大縮小        ⌘Z 取消   ⇧⌘Z やり直し   C 全消去   ⌘S 保存してクリップボードへ   ⌘O 保存先   H ヘルプ   ⌘Q 終了",
                     at: CGPoint(x: 22, y: top - 72), size: 12, color: gray)
        }
        if let toast {
            let r = displayRect
            drawCentered(toast, in: CGRect(x: r.minX, y: r.minY + 16, width: r.width, height: 40), size: 14,
                         color: .white, background: NSColor(white: 0.1, alpha: 0.85))
        }
    }

    private func attrs(_ size: CGFloat, _ color: NSColor) -> [NSAttributedString.Key: Any] {
        [.font: NSFont.systemFont(ofSize: size), .foregroundColor: color]
    }

    private func drawText(_ s: String, at p: CGPoint, size: CGFloat, color: NSColor) {
        (s as NSString).draw(at: p, withAttributes: attrs(size, color))
    }

    private func drawCentered(_ s: String, in rect: CGRect, size: CGFloat, color: NSColor, background: NSColor?) {
        let a = attrs(size, color)
        let ts = (s as NSString).size(withAttributes: a)
        let p = CGPoint(x: rect.midX - ts.width / 2, y: rect.midY - ts.height / 2)
        if let background {
            background.setFill()
            NSBezierPath(roundedRect: CGRect(x: p.x - 14, y: p.y - 7, width: ts.width + 28, height: ts.height + 14),
                         xRadius: 10, yRadius: 10).fill()
        }
        (s as NSString).draw(at: p, withAttributes: a)
    }
}

extension DrawView: NSTextFieldDelegate {
    /// 欄の Return で確定、Esc で取り消す(日本語の変換中の Return と Esc は入力メソッドが使うので、ここへは来ない)
    func control(_ control: NSControl, textView: NSTextView, doCommandBy sel: Selector) -> Bool {
        switch sel {
        case #selector(NSResponder.insertNewline(_:)):
            endText(keep: true)
        case #selector(NSResponder.cancelOperation(_:)), #selector(NSResponder.complete(_:)):   // Esc は complete: で来る
            endText(keep: false)
        default:
            return false
        }
        return true
    }

    /// ほかを押して欄から離れたら確定する
    func controlTextDidEndEditing(_ obj: Notification) { endText(keep: true) }
}

// MARK: - アプリ

final class AppDelegate: NSObject, NSApplicationDelegate {
    private var window: NSWindow!
    private let view = DrawView(frame: .zero)

    func applicationDidFinishLaunching(_ notification: Notification) {
        let screen = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1400, height: 900)
        let rect = screen.insetBy(dx: screen.width * 0.04, dy: screen.height * 0.04)
        window = NSWindow(contentRect: rect, styleMask: [.titled, .closable, .miniaturizable, .resizable],
                          backing: .buffered, defer: false)
        window.title = "kiri-draw — \(shown(saveDir))"
        window.contentView = view
        window.makeKeyAndOrderFront(nil)
        window.makeFirstResponder(view)

        let mainMenu = NSMenu()
        let appItem = NSMenuItem()
        mainMenu.addItem(appItem)
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "kiri-draw を終了", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appItem.submenu = appMenu
        // 文字の欄で ⌘X ⌘C ⌘V ⌘A を効かせる(メニューにないと効かない)
        let editItem = NSMenuItem()
        mainMenu.addItem(editItem)
        let editMenu = NSMenu(title: "編集")
        editMenu.addItem(withTitle: "カット", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "コピー", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "ペースト", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: "すべてを選択", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editItem.submenu = editMenu
        NSApp.mainMenu = mainMenu

        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationDidResignActive(_ notification: Notification) { view.exitDraw() }
    func applicationWillTerminate(_ notification: Notification) { view.exitDraw() }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }
}

_ = saveDir   // 引数の誤りは窓を開く前に言う
let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
