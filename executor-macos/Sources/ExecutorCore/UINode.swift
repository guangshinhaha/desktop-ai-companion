/// A read-only snapshot of one element in an app's accessibility tree.
/// The resolver works on snapshots, so it can be tested without any app running.
/// Field values are never copied into a snapshot (PDPA: store roles and labels, not values).
public final class UINode {
    public let role: String
    public let label: String?
    public let domId: String?
    public internal(set) var children: [UINode]
    public internal(set) weak var parent: UINode?
    /// The live element behind the snapshot (an `AXUIElement` in the macOS adapter).
    public let handle: Any?
    /// The accessibility subrole (`AXDialog`, `AXApplicationDialog`), where the app gives one.
    public let subrole: String?

    public init(role: String, label: String? = nil, domId: String? = nil,
                children: [UINode] = [], handle: Any? = nil, subrole: String? = nil) {
        self.subrole = subrole
        self.role = role; self.label = label; self.domId = domId
        self.children = children; self.handle = handle
        for c in children { c.parent = self }
    }

    /// All nodes below this one, document order, not including this node.
    public var descendants: [UINode] {
        var out: [UINode] = []
        var stack = Array(children.reversed())
        while let n = stack.popLast() {
            out.append(n)
            stack.append(contentsOf: n.children.reversed())
        }
        return out
    }

    /// Where this node sits, in the shape the recorder writes and `Resolver.byPath` reads: from the nearest
    /// `AXWebArea` or `AXWindow` above it, then `Role:N`, counting nodes of the same role in document order
    /// below that container. For example `["AXWebArea", "AXButton:3"]`, or `["AXButton:3"]` under a window.
    /// Nil only when no such container is above the node. Unlike the recorder's `Classifier.maxPathNodes`
    /// there is no node cap: the snapshot is already in memory, and a cap would turn both sides of a
    /// comparison into nil on a large page, so the check would pass without looking.
    public var recordedPath: [String]? {
        var container: UINode?
        var p = parent
        while let n = p {
            if n.role == "AXWebArea" || n.role == "AXWindow" { container = n; break }
            p = n.parent
        }
        guard let container else { return nil }
        var index = 0
        var stack = Array(container.children.reversed())
        while let n = stack.popLast() {
            if n.role == role {
                index += 1
                if n === self {
                    return container.role == "AXWebArea" ? ["AXWebArea", "\(role):\(index)"] : ["\(role):\(index)"]
                }
            }
            stack.append(contentsOf: n.children.reversed())
        }
        return nil
    }

    func ancestors() -> [UINode] {
        var out: [UINode] = []
        var p = parent
        while let n = p { out.append(n); p = n.parent }
        return out
    }
}
