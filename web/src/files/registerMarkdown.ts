// Registers the Markdown file viewer (PRD-37 C9); imported once by registerViewers.ts.
import MarkdownViewer from '../components/files/MarkdownViewer.vue'
import { registerViewer } from './viewers'

registerViewer('markdown', MarkdownViewer)
