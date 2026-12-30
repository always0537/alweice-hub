import ImageViewer from '../components/files/ImageViewer.vue'
import MarkdownViewer from '../components/files/MarkdownViewer.vue'
import { registerViewer } from './viewers'

registerViewer('markdown', MarkdownViewer)
registerViewer('image', ImageViewer)
