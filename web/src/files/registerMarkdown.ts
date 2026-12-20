// Registers the Markdown and picture file viewers (PRD-37 C9); imported once by registerViewers.ts.
import ImageViewer from '../components/files/ImageViewer.vue'
import MarkdownViewer from '../components/files/MarkdownViewer.vue'
import { registerViewer } from './viewers'

registerViewer('markdown', MarkdownViewer)
registerViewer('image', ImageViewer)
