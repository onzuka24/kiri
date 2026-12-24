// kiri-notify (#266): a panel that asks, and prints the button pressed.
//
//     kiri-notify --title TITLE --text TEXT --button FIRST [--button SECOND]
//
// The panel is my-task-manager's intervention's: it never takes the
// keyboard (a non-activating panel), shows over full screen Spaces too,
// stays when another application comes to the front, dark, at the bottom
// right of the screen with the pointer, until a button is pressed (with the
// mouse: no keys). The button's title goes to the standard output, and it ends (0).
// The standard input closed (who asked needs no answer now), it ends with
// nothing (1). It knows nothing of kiri: the hub of every kiri runs it for
// its rest's interventions (`KiriHub.Tasks`).
//
// Build: `mix notify.build` in hub/ (`swiftc`, to priv/native/kiri-notify).

import AppKit

func usage() -> Never {
    FileHandle.standardError.write(Data("usage: kiri-notify --title TITLE --text TEXT --button FIRST [--button SECOND]\n".utf8))
    exit(2)
}

var title = ""
var text = ""
var buttons: [String] = []
var args = CommandLine.arguments.dropFirst().makeIterator()
while let a = args.next() {
    guard let v = args.next() else { usage() }
    switch a {
    case "--title": title = v
    case "--text": text = v
    case "--button": buttons.append(v)
    default: usage()
    }
}
if buttons.isEmpty || buttons.count > 2 { usage() }

/// Never the key window: the keys typed go on to the application in front
/// (2026-12-25: able to be key, it took them while it showed).
final class Panel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

/// The first click presses it, as the panel is never the key window.
final class Button: NSButton {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

final class Answer: NSObject {
    @objc func pressed(_ sender: NSButton) {
        print(sender.title)
        fflush(stdout)
        exit(0)
    }
}

let app = NSApplication.shared
// No Dock icon, no menu bar: it never becomes the application in front.
app.setActivationPolicy(.accessory)
let answer = Answer()
let width: CGFloat = 440

let titleLabel = NSTextField(labelWithString: title)
titleLabel.font = .boldSystemFont(ofSize: 16)
let textLabel = NSTextField(wrappingLabelWithString: text)
textLabel.font = .systemFont(ofSize: 14)
textLabel.preferredMaxLayoutWidth = width - 56

let row = NSStackView()
row.orientation = .horizontal
row.spacing = 12
for (i, name) in buttons.enumerated() {
    let b = Button(title: name, target: answer, action: #selector(Answer.pressed(_:)))
    b.bezelStyle = .rounded
    b.controlSize = .large
    if i == 0 { b.bezelColor = .controlAccentColor }
    row.addArrangedSubview(b)
}

let stack = NSStackView(views: [titleLabel, textLabel, row])
stack.orientation = .vertical
stack.alignment = .leading
stack.spacing = 12
stack.edgeInsets = NSEdgeInsets(top: 22, left: 28, bottom: 22, right: 28)
stack.translatesAutoresizingMaskIntoConstraints = false

let back = NSVisualEffectView()
back.material = .hudWindow
back.blendingMode = .behindWindow
back.state = .active
back.wantsLayer = true
back.layer?.cornerRadius = 16
back.layer?.masksToBounds = true
back.addSubview(stack)
NSLayoutConstraint.activate([
    stack.leadingAnchor.constraint(equalTo: back.leadingAnchor),
    stack.trailingAnchor.constraint(equalTo: back.trailingAnchor),
    stack.topAnchor.constraint(equalTo: back.topAnchor),
    stack.bottomAnchor.constraint(equalTo: back.bottomAnchor),
    back.widthAnchor.constraint(equalToConstant: width),
])

let panel = Panel(contentRect: NSRect(x: 0, y: 0, width: width, height: 160), styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
panel.isFloatingPanel = true
panel.level = .statusBar
// Every Space, full screen ones too; and not hidden when another
// application is active (which it always is).
panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
panel.hidesOnDeactivate = false
panel.isOpaque = false
panel.backgroundColor = .clear
panel.hasShadow = true
panel.isMovableByWindowBackground = true
// Dark whatever the system's appearance (the person's choice, 2026-12-25).
panel.appearance = NSAppearance(named: .darkAqua)
panel.contentView = back
back.layoutSubtreeIfNeeded()
panel.setContentSize(back.fittingSize)

// The bottom right of the screen with the pointer (the person is looking
// there; the corner keeps the middle for the work, the person's choice).
let pointer = NSEvent.mouseLocation
if let screen = NSScreen.screens.first(where: { NSMouseInRect(pointer, $0.frame, false) }) ?? NSScreen.main {
    let f = screen.visibleFrame
    let size = panel.frame.size
    let margin: CGFloat = 20
    panel.setFrameOrigin(NSPoint(x: f.maxX - size.width - margin, y: f.minY + margin))
}

// Who asked closes the standard input when it needs no answer now.
Thread.detachNewThread {
    while !FileHandle.standardInput.availableData.isEmpty {}
    exit(1)
}

panel.orderFrontRegardless()
NSSound(named: "Glass")?.play()
app.run()
