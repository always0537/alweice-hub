// Shows html files in their sandboxed preview (PRD-37 I15).
import HtmlViewer from '../components/files/HtmlViewer.vue'
import { registerViewer } from './viewers'

registerViewer('html', HtmlViewer)
