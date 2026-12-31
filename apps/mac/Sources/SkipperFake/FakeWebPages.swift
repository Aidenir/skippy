import Foundation
import SkipperProtocol

/// Web pages that agents pretend to run. Nothing listens there.
extension FakeServer {
    @discardableResult
    func addWebPage(at port: UInt16, in chatId: ChatId) -> WebPage {
        let page = WebPage(
            id: UUID().uuidString, projectId: chats[chatId]?.projectId,
            taskId: chats[chatId]?.taskId, chatId: chatId, terminalId: nil, port: port,
            onlyLocal: false, open: true)
        set(page)
        return page
    }

    /// A page that is not open leaves.
    func set(_ page: WebPage) {
        webPages[page.id] = page.open ? page : nil
        publish(.webPage(page))
    }
}
