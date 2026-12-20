// Registers every file viewer (PRD-37 I15); App imports it once. Each later viewer adds one
// import of its own registering module here.
import OtherViewer from '../components/files/OtherViewer.vue'
import TextViewer from '../components/files/TextViewer.vue'
import { registerViewer } from './viewers'
import './registerHtml'
import './registerMarkdown'

registerViewer('text', TextViewer)
registerViewer('other', OtherViewer)
