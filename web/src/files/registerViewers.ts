import OtherViewer from '../components/files/OtherViewer.vue'
import TextViewer from '../components/files/TextViewer.vue'
import { registerViewer } from './viewers'
import './registerHtml'
import './registerMarkdown'

registerViewer('text', TextViewer)
registerViewer('other', OtherViewer)
